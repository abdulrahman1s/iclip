//! The paired phone gets in, and nobody else.
mod phone;

use iclip::pair;
use idevice::remote_pairing::{
    PairableHostInfo, PeerIdentity, RemotePairingClient, RpPairingFile, RpPairingSocket,
};
use phone::{Answer, ID, answer, ask_to_pair, connection, key};

async fn verify(who: Answer, pairing: &RpPairingFile) -> (Result<(), String>, bool) {
    let (client, server) = connection().await;
    let phone = tokio::spawn(answer(server, who));
    let mut client = RemotePairingClient::new(RpPairingSocket::new(client), "test");
    client.attempt_pair_verify().await.unwrap();
    let result = client.validate_pairing(&mut pairing.clone()).await;
    drop(client);
    (
        result.map_err(|e| e.to_string()),
        phone.await.unwrap_or(false),
    )
}

fn paired() -> RpPairingFile {
    let mut pairing = RpPairingFile::generate("test");
    let public = key(1).verifying_key().to_bytes();
    pairing.peer = Some(PeerIdentity::new(ID.to_vec(), &public).unwrap());
    // Through its stored form, as in real use.
    RpPairingFile::from_bytes(&pairing.to_bytes()).unwrap()
}

#[tokio::test]
async fn the_paired_phone_is_accepted() {
    assert_eq!(verify(Answer::Phone, &paired()).await, (Ok(()), true));
}

#[tokio::test]
async fn impostors_are_refused_and_learn_nothing() {
    for who in [
        Answer::WrongKey,
        Answer::Replay,
        Answer::OtherName,
        Answer::NoProof,
    ] {
        let (result, revealed) = verify(who, &paired()).await;
        let error = result.unwrap_err();
        assert!(error.contains("did not prove its identity"), "{error}");
        assert!(!revealed);
    }
}

#[tokio::test]
async fn a_pairing_without_an_identity_is_useless() {
    let (client, _server) = connection().await;
    let mut client = RemotePairingClient::new(RpPairingSocket::new(client), "test");
    let mut pairing = RpPairingFile::generate("test");
    assert!(client.validate_pairing(&mut pairing).await.is_err());
}

async fn pair_with(typed: Option<&'static str>, signer: u8) -> (Option<RpPairingFile>, bool) {
    let (client, server) = connection().await;
    let (show, pin) = tokio::sync::oneshot::channel();
    let phone = tokio::spawn(ask_to_pair(client, pin, typed, key(signer), key(1)));
    let mut pairing = RpPairingFile::generate("test");
    let info = PairableHostInfo::generate("Linux", "Mac17,7");
    let result = pair::accept(server, &info, &mut pairing, |pin| show.send(pin).unwrap()).await;
    if let Err(error) = &result {
        eprintln!("{error:#}");
    }
    (result.ok().map(|_| pairing), phone.await.unwrap().is_some())
}

#[tokio::test]
async fn pairing_remembers_the_phone() {
    let (pairing, satisfied) = pair_with(None, 1).await;
    assert!(satisfied);
    let pairing = RpPairingFile::from_bytes(&pairing.unwrap().to_bytes()).unwrap();
    assert_eq!(pairing.peer, paired().peer);
    assert_eq!(pairing.alt_irk, Some(vec![5; 16]));
    assert_eq!(verify(Answer::Phone, &pairing).await, (Ok(()), true));
    assert!(verify(Answer::WrongKey, &pairing).await.0.is_err());
}

#[tokio::test]
async fn pairing_needs_the_pin_and_the_key() {
    assert!(pair_with(Some("nopin0"), 1).await.0.is_none());
    assert!(pair_with(None, 2).await.0.is_none());
}
