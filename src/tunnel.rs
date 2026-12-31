//! Finds the paired phone on the local network and opens the encrypted tunnel
//! to its developer services.
use anyhow::{Context, Result, anyhow, ensure};
use idevice::{
    ReadWrite, RemoteXpcClient, RsdService,
    remote_pairing::{
        PeerDevice, RemotePairingClient, RpPairingFile, RpPairingSocket,
        connect_tls_psk_tunnel_native,
    },
    rsd::RsdHandshake,
    tcp::{adapter::Adapter, handle::AdapterHandle},
};
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::{net::TcpStream, time::timeout};

const SERVICE: &str = "_remotepairing._tcp.local.";
/// Short, as each search begins with a question that a phone which has just woken
/// up answers at once; later ones come ever more rarely.
const SEARCH: Duration = Duration::from_secs(10);
const STEP: Duration = Duration::from_secs(8);

pub struct Tunnel {
    handle: AdapterHandle,
    handshake: RsdHandshake,
}

/// The pairing, which systemd decrypts for this service only.
pub fn pairing() -> Result<RpPairingFile> {
    let folder = std::env::var_os("CREDENTIALS_DIRECTORY").context("not started by systemd")?;
    let bytes = std::fs::read(std::path::Path::new(&folder).join("pairing"))?;
    let pairing = RpPairingFile::from_bytes(&bytes)?;
    ensure!(
        pairing.peer.is_some(),
        "this pairing does not say which phone it is for: pair again"
    );
    Ok(pairing)
}

/// mDNS on the home network only, not on VPN and container interfaces.
pub fn mdns() -> Result<ServiceDaemon> {
    let mdns = ServiceDaemon::new()?;
    if let Ok(interface) = std::env::var("ICLIP_INTERFACE") {
        mdns.disable_interface(IfKind::All)?;
        mdns.enable_interface(IfKind::Name(interface))?;
    }
    Ok(mdns)
}

/// Phones change their advertised name; only a paired computer can tell from
/// the tag which one is its own. This is a filter: the handshake is the proof.
fn is_ours(pairing: &RpPairingFile, identifier: Option<&str>, tag: Option<&str>) -> bool {
    match (&pairing.alt_irk, identifier, tag) {
        (Some(key), Some(identifier), Some(tag)) => {
            PeerDevice::validate_auth_tag(key, identifier, tag)
        }
        _ => false,
    }
}

async fn find(pairing: &RpPairingFile) -> Result<SocketAddr> {
    let mdns = mdns()?;
    let events = mdns.browse(SERVICE)?;
    let search = async {
        while let Ok(event) = events.recv_async().await {
            let ServiceEvent::ServiceResolved(info) = event else {
                continue;
            };
            if !is_ours(
                pairing,
                info.get_property_val_str("identifier"),
                info.get_property_val_str("authTag"),
            ) {
                continue;
            }
            let address = info
                .get_addresses()
                .iter()
                .map(|address| address.to_ip_addr())
                .find(IpAddr::is_ipv4);
            if let Some(address) = address {
                return Ok(SocketAddr::new(address, info.get_port()));
            }
        }
        Err(anyhow!("mDNS stopped"))
    };
    let found = timeout(SEARCH, search).await;
    let _ = mdns.shutdown();
    found.context("the phone is not on this network")?
}

/// A locked phone sleeps and answers only now and then. Give up on it after ten
/// minutes, which also covers a phone that has left.
fn outlast_sleep(stream: &TcpStream) -> std::io::Result<()> {
    let minute = Duration::from_secs(60);
    let probes = socket2::TcpKeepalive::new()
        .with_time(minute)
        .with_interval(minute)
        .with_retries(9);
    socket2::SockRef::from(stream).set_tcp_keepalive(&probes)
}

impl Tunnel {
    pub async fn open(pairing: &RpPairingFile) -> Result<Self> {
        let address = find(pairing).await?;
        Self::connect(pairing, address).await
    }

    pub async fn connect(pairing: &RpPairingFile, address: SocketAddr) -> Result<Self> {
        let stream = timeout(STEP, TcpStream::connect(address)).await??;
        let mut client = RemotePairingClient::new(RpPairingSocket::new(stream), "iclip");
        timeout(STEP, async {
            client.attempt_pair_verify().await?;
            // Fails unless the phone proves it is the one that was paired.
            client.validate_pairing(&mut pairing.clone()).await
        })
        .await
        .context("the phone did not answer")?
        .context("pairing check")?;
        timeout(STEP * 2, async {
            let port = client.create_tcp_listener().await?;
            let stream = TcpStream::connect((address.ip(), port)).await?;
            outlast_sleep(&stream)?;
            let tunnel = connect_tls_psk_tunnel_native(stream, client.encryption_key()).await?;
            let (ours, theirs, port) = (
                tunnel.info.client_address.parse()?,
                tunnel.info.server_address.parse()?,
                tunnel.info.server_rsd_port,
            );
            let mut handle =
                Adapter::new(Box::new(tunnel.into_inner()), ours, theirs).to_async_handle();
            let handshake = RsdHandshake::new(handle.connect(port).await?).await?;
            Ok(Self { handle, handshake })
        })
        .await
        .context("the tunnel did not open")?
    }

    pub fn has(&self, service: &str) -> bool {
        self.handshake.services.contains_key(service)
    }

    pub fn features(&self, service: &str) -> &[String] {
        self.handshake
            .services
            .get(service)
            .and_then(|service| service.features.as_deref())
            .unwrap_or_default()
    }

    pub fn property(&self, name: &str) -> Option<&plist::Value> {
        self.handshake.properties.get(name)
    }

    pub async fn service<T: RsdService>(&mut self) -> Result<T> {
        Ok(T::connect_rsd(&mut self.handle, &mut self.handshake).await?)
    }

    pub async fn xpc(&mut self, name: &str) -> Result<RemoteXpcClient<Box<dyn ReadWrite>>> {
        let service = self
            .handshake
            .services
            .get(name)
            .context("missing service")?;
        let stream: Box<dyn ReadWrite> = Box::new(self.handle.connect(service.port).await?);
        let mut client = RemoteXpcClient::new(stream).await?;
        client.do_handshake().await?;
        Ok(client)
    }

    /// For library calls that open several connections themselves.
    pub fn parts(&mut self) -> (&mut AdapterHandle, &mut RsdHandshake) {
        (&mut self.handle, &mut self.handshake)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use idevice::remote_pairing::compute_auth_tag;

    #[test]
    fn only_our_phone_is_contacted() {
        let mut pairing = RpPairingFile::generate("test");
        let tag = STANDARD.encode(compute_auth_tag(&[7; 16], "name"));
        assert!(!is_ours(&pairing, Some("name"), Some(&tag)));
        pairing.alt_irk = Some(vec![7; 16]);
        assert!(is_ours(&pairing, Some("name"), Some(&tag)));
        assert!(!is_ours(&pairing, Some("other"), Some(&tag)));
        assert!(!is_ours(&pairing, Some("name"), None));
    }
}
