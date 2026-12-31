//! The phone of nix/tests/pairing.nix: pairs once, and then waits to be found.
#[allow(dead_code)]
#[path = "../tests/phone/mod.rs"]
mod phone;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use phone::{Answer, answer, ask_to_pair, key};
use tokio::net::{TcpListener, TcpStream};

async fn browse(service: &str) -> mdns_sd::ResolvedService {
    let mdns = mdns_sd::ServiceDaemon::new().unwrap();
    mdns.set_service_name_len_max(30).unwrap();
    let events = mdns.browse(service).unwrap();
    loop {
        if let mdns_sd::ServiceEvent::ServiceResolved(info) = events.recv_async().await.unwrap() {
            return *info;
        }
    }
}

/// fake-phone <own address> <pin file>
#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let info = browse("_remotepairing-pairable-host._tcp.local.").await;
    eprintln!(
        "found {:?} {:?}",
        info.get_property_val_str("name"),
        info.get_addresses()
    );
    let address = info
        .get_addresses()
        .iter()
        .map(|a| a.to_ip_addr())
        .find(|a| a.is_ipv4())
        .unwrap();
    let stream = TcpStream::connect((address, info.get_port()))
        .await
        .unwrap();
    let (tell, pin) = tokio::sync::oneshot::channel();
    let file = args[2].clone();
    tokio::spawn(async move {
        loop {
            if let Ok(pin) = std::fs::read_to_string(&file) {
                tell.send(pin.trim().to_owned()).unwrap();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    });
    ask_to_pair(stream, pin, None, key(1), key(1))
        .await
        .expect("pairing failed");
    eprintln!("PHONE PAIRED");

    let listener = TcpListener::bind((args[1].as_str(), 49152)).await.unwrap();
    let tag = STANDARD.encode(idevice::remote_pairing::compute_auth_tag(
        &[5; 16],
        "changing-name",
    ));
    let mdns = mdns_sd::ServiceDaemon::new().unwrap();
    let records = [("identifier", "changing-name"), ("authTag", tag.as_str())];
    mdns.register(
        mdns_sd::ServiceInfo::new(
            "_remotepairing._tcp.local.",
            "changing-name",
            "phone.local.",
            args[1].as_str(),
            49152,
            &records[..],
        )
        .unwrap(),
    )
    .unwrap();
    loop {
        let (stream, from) = listener.accept().await.unwrap();
        let who = if std::path::Path::new("/tmp/impostor").exists() {
            Answer::WrongKey
        } else {
            Answer::Phone
        };
        let revealed = answer(stream, who).await;
        eprintln!(
            "CONTACT from {from}: impostor={} trusted={revealed}",
            who == Answer::WrongKey
        );
    }
}
