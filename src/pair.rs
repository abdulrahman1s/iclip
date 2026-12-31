//! Pairs with a phone that asks for it: since iOS 27 the phone finds the
//! computer and the user types the computer's PIN, so no cable is involved.
//! The PIN proves both sides to each other. The pairing goes to stdout.
use crate::tunnel::mdns;
use anyhow::{Context, Result, bail};
use idevice::remote_pairing::{
    PAIRABLE_HOST_SERVICE_TYPE, PairableHost, PairableHostInfo, RpPairingFile, RpPairingSocket,
};
use mdns_sd::ServiceInfo;
use std::{collections::HashMap, io::Write, net::SocketAddr, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

const ATTEMPTS: usize = 5;

pub async fn run() -> Result<()> {
    let address: SocketAddr = std::env::var("ICLIP_ADDRESS")
        .context("ICLIP_ADDRESS is not set")?
        .parse()?;
    let listener = TcpListener::bind(address).await?;
    let name = std::env::var("ICLIP_NAME").unwrap_or_else(|_| "Linux".into());

    // A new identifier each time, so that the phone does not mix up pairings.
    let mut pairing = RpPairingFile::generate(&uuid::Uuid::new_v4().to_string());
    let info = PairableHostInfo::generate(name, "Mac17,7");
    let records: HashMap<String, String> = info
        .mdns_txt_records(&pairing.identifier)
        .into_iter()
        .collect();
    let mdns = mdns()?;
    // Apple's name is longer than the standard allows; the default limit would
    // drop it without an error here.
    mdns.set_service_name_len_max(30)?;
    mdns.register(ServiceInfo::new(
        PAIRABLE_HOST_SERVICE_TYPE,
        &pairing.identifier,
        &format!("{}.local.", pairing.identifier),
        address.ip(),
        address.port(),
        records,
    )?)?;
    eprintln!("Waiting for the iPhone. Choose \"{}\" there.", info.name);

    for _ in 0..ATTEMPTS {
        let (stream, from) = listener.accept().await?;
        eprintln!("{} is asking to pair.", from.ip());
        let show = |pin: String| eprintln!("\n    PIN: {pin}\n");
        match accept(stream, &info, &mut pairing, show).await {
            Ok(phone) => {
                eprintln!("Paired with {phone}.");
                std::io::stdout().write_all(&pairing.to_bytes())?;
                let _ = mdns.shutdown();
                return Ok(());
            }
            Err(error) => eprintln!("That did not work: {error:#}. Try again."),
        }
    }
    bail!("too many failed attempts")
}

pub async fn accept(
    stream: TcpStream,
    info: &PairableHostInfo,
    pairing: &mut RpPairingFile,
    show_pin: impl FnOnce(String),
) -> Result<String> {
    let mut host = PairableHost::new(RpPairingSocket::new_device(stream), info.clone());
    let phone = timeout(
        Duration::from_secs(120),
        host.accept(pairing, async |pin| show_pin(pin)),
    )
    .await
    .context("the phone took too long")??;
    Ok(phone
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect())
}
