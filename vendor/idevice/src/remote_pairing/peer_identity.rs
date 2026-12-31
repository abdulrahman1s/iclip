//! The device's long-term identity: learned while pairing, demanded on every
//! later connection. Without this check whoever answers is taken for the device.

use ed25519_dalek::{Signature, VerifyingKey};

use crate::IdeviceError;

use super::{
    errors::RemotePairingError,
    tlv::{self, PairingDataComponentType as Tt},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerIdentity {
    pub identifier: Vec<u8>,
    pub public_key: VerifyingKey,
}

fn untrusted(why: &str) -> IdeviceError {
    RemotePairingError::PeerNotAuthenticated(why.into()).into()
}

impl PeerIdentity {
    pub fn new(identifier: Vec<u8>, public_key: &[u8]) -> Result<Self, IdeviceError> {
        let public_key = <&[u8; 32]>::try_from(public_key)
            .ok()
            .and_then(|key| VerifyingKey::from_bytes(key).ok())
            .filter(|key| !key.is_weak())
            .ok_or_else(|| untrusted("invalid identity key"))?;
        if identifier.is_empty() {
            return Err(untrusted("empty identifier"));
        }
        Ok(Self {
            identifier,
            public_key,
        })
    }

    /// The identity in a decrypted pair-setup message, which has to be signed
    /// with its own key over `session_x || identifier || public key`.
    pub(super) fn from_pair_setup(
        entries: &[tlv::TLV8Entry],
        session_x: &[u8; 32],
    ) -> Result<Self, IdeviceError> {
        let key = tlv::collect_component_data(entries, Tt::PublicKey);
        let peer = Self::new(tlv::collect_component_data(entries, Tt::Identifier), &key)?;
        peer.check(entries, &[session_x, &peer.identifier, &key])?;
        Ok(peer)
    }

    /// Checks the decrypted proof of pair-verify. The signature covers both
    /// temporary keys, so it is worth nothing in any other connection.
    pub(super) fn check_pair_verify(
        &self,
        entries: &[tlv::TLV8Entry],
        device_x: &[u8; 32],
        host_x: &[u8; 32],
    ) -> Result<(), IdeviceError> {
        if tlv::collect_component_data(entries, Tt::Identifier) != self.identifier {
            return Err(untrusted("another device answered"));
        }
        self.check(entries, &[device_x, &self.identifier, host_x])
    }

    fn check(&self, entries: &[tlv::TLV8Entry], signed: &[&[u8]]) -> Result<(), IdeviceError> {
        let signature = tlv::collect_component_data(entries, Tt::Signature);
        let signature =
            Signature::from_slice(&signature).map_err(|_| untrusted("no valid signature"))?;
        self.public_key
            .verify_strict(&signed.concat(), &signature)
            .map_err(|_| untrusted("wrong signature"))
    }
}
