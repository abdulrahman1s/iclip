//! A stand-in for an iPhone, written from the protocol and not from the library,
//! and impostors that know everything about the phone except its private key.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use ed25519_dalek::{Signer, SigningKey, Verifier};
use hkdf::Hkdf;
use idevice_srp::{client::SrpClient, groups::G_3072};
use serde_json::{Value, json};
use sha2::Sha512;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use x25519_dalek::{EphemeralSecret, PublicKey};

pub const ID: &[u8] = b"5A8E3C52-0000-4000-8000-PHONE";
const IDENTIFIER: u8 = 1;
const SALT: u8 = 2;
const PUBLIC_KEY: u8 = 3;
const PROOF: u8 = 4;
const ENCRYPTED: u8 = 5;
const STATE: u8 = 6;
const SIGNATURE: u8 = 10;
const INFO: u8 = 17;

fn tlv(entries: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (kind, data) in entries {
        for part in data.chunks(255) {
            out.extend([*kind, part.len() as u8]);
            out.extend(part);
        }
    }
    out
}

fn field(mut bytes: &[u8], wanted: u8) -> Vec<u8> {
    let mut out = Vec::new();
    while let [kind, length, rest @ ..] = bytes {
        let (data, next) = rest.split_at(*length as usize);
        if *kind == wanted {
            out.extend(data);
        }
        bytes = next;
    }
    out
}

fn derive(secret: &[u8], salt: &str, info: &str) -> [u8; 32] {
    let mut key = [0; 32];
    Hkdf::<Sha512>::new(Some(salt.as_bytes()), secret)
        .expand(info.as_bytes(), &mut key)
        .unwrap();
    key
}

fn seal(key: &[u8; 32], name: &[u8; 8], msg: &[u8]) -> Vec<u8> {
    let nonce = [&[0; 4], &name[..]].concat();
    ChaCha20Poly1305::new(key.into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg, aad: b"" })
        .unwrap()
}

fn unseal(key: &[u8; 32], name: &[u8; 8], msg: &[u8]) -> Vec<u8> {
    let nonce = [&[0; 4], &name[..]].concat();
    ChaCha20Poly1305::new(key.into())
        .decrypt(Nonce::from_slice(&nonce), Payload { msg, aad: b"" })
        .unwrap()
}

struct Wire(TcpStream);
impl Wire {
    async fn send(&mut self, value: Value) {
        let body =
            json!({"message": {"plain": {"_0": value}}, "originatedBy": "x", "sequenceNumber": 0});
        let body = body.to_string();
        self.0.write_all(b"RPPairing").await.unwrap();
        self.0.write_u16(body.len() as u16).await.unwrap();
        self.0.write_all(body.as_bytes()).await.unwrap();
    }
    /// `None` when the other side hung up.
    async fn receive(&mut self) -> Option<Value> {
        let mut magic = [0; 9];
        self.0.read_exact(&mut magic).await.ok()?;
        let mut body = vec![0; self.0.read_u16().await.ok()? as usize];
        self.0.read_exact(&mut body).await.ok()?;
        let value: Value = serde_json::from_slice(&body).unwrap();
        Some(value["message"]["plain"]["_0"].clone())
    }
    async fn send_tlv(&mut self, bytes: &[u8]) {
        let data = STANDARD.encode(bytes);
        self.send(json!({"event": {"_0": {"pairingData": {"_0": {"data": data}}}}}))
            .await;
    }
    async fn receive_tlv(&mut self) -> Option<Vec<u8>> {
        let value = self.receive().await?;
        let data = value["event"]["_0"]["pairingData"]["_0"]["data"].as_str()?;
        Some(STANDARD.decode(data).unwrap())
    }
}

pub async fn connection() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    (client, listener.accept().await.unwrap().0)
}

pub fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

/// Who answers when the bridge looks for the phone.
#[derive(Clone, Copy, PartialEq)]
pub enum Answer {
    Phone,
    WrongKey,
    /// A real signature of the phone, from an earlier connection.
    Replay,
    OtherName,
    NoProof,
}

/// Returns whether the bridge went on to reveal its own identity.
pub async fn answer(stream: TcpStream, who: Answer) -> bool {
    let mut wire = Wire(stream);
    wire.receive().await.unwrap();
    wire.send(json!({"response": {"_1": {"handshake": {"_0": {"ok": true}}}}}))
        .await;
    let host = field(&wire.receive_tlv().await.unwrap(), PUBLIC_KEY);

    let secret = EphemeralSecret::random_from_rng(&mut rand::rng());
    let ours = PublicKey::from(&secret);
    let shared = secret.diffie_hellman(&PublicKey::from(<[u8; 32]>::try_from(&host[..]).unwrap()));
    let session = derive(
        shared.as_bytes(),
        "Pair-Verify-Encrypt-Salt",
        "Pair-Verify-Encrypt-Info",
    );

    let name = if who == Answer::OtherName {
        &b"other"[..]
    } else {
        ID
    };
    let signed_host = if who == Answer::Replay {
        vec![9; 32]
    } else {
        host.clone()
    };
    let signature = key(if who == Answer::WrongKey { 2 } else { 1 })
        .sign(&[ours.as_bytes(), name, &signed_host].concat())
        .to_bytes();
    let proof = seal(
        &session,
        b"PV-Msg02",
        &tlv(&[(IDENTIFIER, name), (SIGNATURE, &signature)]),
    );
    let mut reply = vec![(STATE, &[2][..]), (PUBLIC_KEY, ours.as_bytes())];
    if who != Answer::NoProof {
        reply.push((ENCRYPTED, &proof));
    }
    wire.send_tlv(&tlv(&reply)).await;

    let Some(third) = wire.receive_tlv().await else {
        return false;
    };
    unseal(&session, b"PV-Msg03", &field(&third, ENCRYPTED));
    wire.send_tlv(&tlv(&[(STATE, &[4])])).await;
    true
}

fn opack(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let string = |s: &[u8]| [&[0x40 + s.len() as u8], s].concat();
    let mut out = vec![0xe0 + entries.len() as u8];
    for (name, value, is_data) in entries {
        out.extend(string(name.as_bytes()));
        out.extend(match is_data {
            true => [&[0x70 + value.len() as u8], *value].concat(),
            false => string(value),
        });
    }
    out
}

/// The phone's side of pairing. `signer` is the key that signs, `claimed` the
/// one it says it has.
pub async fn ask_to_pair(
    stream: TcpStream,
    pin: tokio::sync::oneshot::Receiver<String>,
    typed: Option<&str>,
    signer: SigningKey,
    claimed: SigningKey,
) -> Option<()> {
    let mut wire = Wire(stream);
    let hello = json!({"hostOptions": {"attemptPairVerify": false}});
    wire.send(json!({"request": {"_0": {"handshake": {"_0": hello}}}}))
        .await;
    wire.receive().await?;
    wire.send_tlv(&tlv(&[(STATE, &[1])])).await;
    let second = wire.receive_tlv().await?;
    let pin = pin.await.unwrap();
    let pin = typed.unwrap_or(&pin);

    let srp = SrpClient::<Sha512>::new(&G_3072);
    let secret = [7; 32];
    let public = srp.compute_public_ephemeral(&secret);
    let (salt, theirs) = (field(&second, SALT), field(&second, PUBLIC_KEY));
    let srp = srp
        .process_reply(
            &secret,
            b"Pair-Setup",
            pin.as_bytes(),
            &salt,
            &theirs,
            false,
        )
        .unwrap();
    wire.send_tlv(&tlv(&[
        (STATE, &[3]),
        (PUBLIC_KEY, &public),
        (PROOF, srp.proof()),
    ]))
    .await;
    // The computer proves that it knows the PIN too.
    srp.verify_server(&field(&wire.receive_tlv().await?, PROOF))
        .ok()?;

    let session = derive(
        srp.key(),
        "Pair-Setup-Encrypt-Salt",
        "Pair-Setup-Encrypt-Info",
    );
    let x = derive(
        srp.key(),
        "Pair-Setup-Controller-Sign-Salt",
        "Pair-Setup-Controller-Sign-Info",
    );
    let public = claimed.verifying_key().to_bytes();
    let signature = signer.sign(&[&x, ID, &public].concat()).to_bytes();
    let info = opack(&[
        ("accountID", ID, false),
        ("altIRK", &[5; 16], true),
        ("model", b"iPhone18,1", false),
        ("name", b"Phone", false),
        ("remotepairing_udid", b"0000-1111", false),
    ]);
    let identity = tlv(&[
        (IDENTIFIER, ID),
        (PUBLIC_KEY, &public),
        (SIGNATURE, &signature),
        (INFO, &info),
    ]);
    let sealed = seal(&session, b"PS-Msg05", &identity);
    wire.send_tlv(&tlv(&[(STATE, &[5]), (ENCRYPTED, &sealed)]))
        .await;

    let last = unseal(
        &session,
        b"PS-Msg06",
        &field(&wire.receive_tlv().await?, ENCRYPTED),
    );
    let x = derive(
        srp.key(),
        "Pair-Setup-Accessory-Sign-Salt",
        "Pair-Setup-Accessory-Sign-Info",
    );
    let public = field(&last, PUBLIC_KEY);
    let host = ed25519_dalek::VerifyingKey::from_bytes(&public[..].try_into().unwrap()).unwrap();
    let signature = ed25519_dalek::Signature::from_slice(&field(&last, SIGNATURE)).unwrap();
    host.verify(
        &[&x[..], &field(&last, IDENTIFIER), &public].concat(),
        &signature,
    )
    .ok()
}
