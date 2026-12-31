//! Mounts Apple's Developer Disk Image, which carries the pasteboard service.
//! The phone drops it when it restarts. Apple signs a ticket for each mount, so
//! this needs the internet, unlike the bridge.
use crate::tunnel::{Tunnel, pairing};
use anyhow::{Context, Result};
use idevice::{
    IdeviceError,
    cryptexd::{Cryptex1Assets, FEATURE_CRYPTEX_INSTALL, install_ddi, installed_ddi},
    mobile_image_mounter::ImageMounter,
};
use plist::{Dictionary, Value};
use std::path::{Path, PathBuf};

const CRYPTEXD: &str = "com.apple.security.cryptexd.remote";

/// `folder` comes from nix/developer-image.nix.
pub async fn run(folder: &Path) -> Result<()> {
    let mut tunnel = Tunnel::open(&pairing()?).await?;
    let as_cryptex = tunnel
        .features(CRYPTEXD)
        .iter()
        .any(|feature| feature == FEATURE_CRYPTEX_INSTALL);
    if as_cryptex {
        cryptex(&mut tunnel, &folder.join("cryptex")).await?
    } else {
        personalized(&mut tunnel, &folder.join("personalized")).await?
    }
    eprintln!("The developer image is mounted.");
    Ok(())
}

async fn cryptex(tunnel: &mut Tunnel, folder: &Path) -> Result<()> {
    let (handle, handshake) = tunnel.parts();
    if installed_ddi(handle, handshake).await?.is_none() {
        let assets = Cryptex1Assets::load(folder).await?;
        install_ddi(handle, handshake, &assets).await?;
    }
    Ok(())
}

async fn personalized(tunnel: &mut Tunnel, folder: &Path) -> Result<()> {
    let mut mounter: ImageMounter = tunnel.service().await?;
    match mounter.lookup_image("Personalized").await {
        Ok(_) => return Ok(()),
        Err(IdeviceError::NotFound) => {}
        Err(error) => return Err(error.into()),
    }
    let manifest = std::fs::read(folder.join("BuildManifest.plist"))
        .with_context(|| format!("no developer image in {}", folder.display()))?;
    let phone = mounter.query_personalization_identifiers(None).await?;
    let (image, trust_cache) = files(
        &plist::from_bytes(&manifest)?,
        number(phone.get("ChipID")).context("no chip ID")?,
        number(phone.get("BoardId")).context("no board ID")?,
    )?;
    let ecid = number(tunnel.property("UniqueChipID")).context("no ECID")?;
    let image = std::fs::read(folder.join(image))?;
    let trust_cache = std::fs::read(folder.join(trust_cache))?;
    let (handle, handshake) = tunnel.parts();
    mounter
        .mount_personalized_rsd(handle, handshake, image, trust_cache, &manifest, None, ecid)
        .await?;
    Ok(())
}

fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Integer(n) => n.as_unsigned().or_else(|| n.as_signed().map(|n| n as u64)),
        Value::String(s) => u64::from_str_radix(s.trim_start_matches("0x"), 16).ok(),
        _ => None,
    }
}

/// The image and trust cache for this chip and board.
fn files(manifest: &Dictionary, chip: u64, board: u64) -> Result<(PathBuf, PathBuf)> {
    let identity = manifest
        .get("BuildIdentities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_dictionary)
        .find(|identity| {
            number(identity.get("ApChipID")) == Some(chip)
                && number(identity.get("ApBoardID")) == Some(board)
        })
        .context(
            "this developer image is older than the phone: a newer iclip may have a newer one",
        )?;
    let path = |name: &str| {
        let mut value = identity.get("Manifest");
        for key in [name, "Info", "Path"] {
            value = value
                .and_then(Value::as_dictionary)
                .and_then(|d| d.get(key));
        }
        value
            .and_then(Value::as_string)
            .map(PathBuf::from)
            .with_context(|| format!("the developer image has no {name}"))
    };
    Ok((path("PersonalizedDMG")?, path("LoadableTrustCache")?))
}
