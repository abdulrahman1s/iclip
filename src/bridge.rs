//! Holds the pairing key and moves copies between the phone and the session.
//! Connected to the phone only while a session listens.
use crate::{
    decode,
    pasteboard::{self, Pasteboard},
    tunnel::{Tunnel, pairing},
    wire::{self, Clip},
};
use anyhow::{Context, Result};
use idevice::remote_pairing::RpPairingFile;
use plist::Value;
use std::{
    os::fd::{FromRawFd, OwnedFd},
    time::Duration,
};
use tokio::{
    net::{UnixListener, UnixStream, unix::OwnedWriteHalf},
    sync::watch,
    time::{sleep, timeout},
};

/// Tells systemd to mount the developer image (nix/module.nix).
const NEEDS_MOUNT: i32 = 3;
const RETRY: Duration = Duration::from_secs(1);
const TRANSFER: Duration = Duration::from_secs(60);

/// What has to outlive a connection, as a locked phone may drop it any time.
#[derive(Default)]
struct State {
    /// The phone's last revision that was dealt with.
    seen: Option<Value>,
    /// Copied on the desktop, not on the phone yet.
    unsent: Option<Clip>,
}

impl State {
    /// Takes note of a copy from the phone; false if it is our own come back,
    /// when the phone took it but the connection broke before it said so.
    /// The phone wins over an unsent copy: it was in use a moment ago.
    fn is_news(&mut self, clip: &Clip) -> bool {
        self.unsent.take().as_ref() != Some(clip)
    }
}

pub async fn run() -> Result<()> {
    let pairing = pairing()?;
    let listener = socket()?;
    let mut state = State::default();
    loop {
        let (session, _) = listener.accept().await?;
        serve(session, &pairing, &mut state).await;
    }
}

/// The socket systemd created, which only the desktop user can open.
fn socket() -> Result<UnixListener> {
    let ours = std::env::var("LISTEN_PID").is_ok_and(|pid| pid == std::process::id().to_string());
    anyhow::ensure!(ours, "not started by its socket");
    // SAFETY: systemd passes the first socket as descriptor 3, and only this
    // function, called once, takes it.
    let socket = unsafe { OwnedFd::from_raw_fd(3) };
    let socket = std::os::unix::net::UnixListener::from(socket);
    socket.set_nonblocking(true)?;
    Ok(UnixListener::from_std(socket)?)
}

async fn serve(session: UnixStream, pairing: &RpPairingFile, state: &mut State) {
    let (mut from, mut to) = session.into_split();
    // Only the newest copy matters if the phone is away or slow.
    let (copied, mut copies) = watch::channel(None);
    let reader = async {
        loop {
            match wire::receive(&mut from).await {
                Ok(Some(clip)) => copied.send_replace(Some(clip)),
                Ok(None) => break,
                Err(error) => {
                    eprintln!("session: {error:#}");
                    break;
                }
            };
        }
    };
    let phone = async {
        let mut last = String::new();
        loop {
            if let Err(error) = share(pairing, state, &mut copies, &mut to).await {
                let error = format!("{error:#}");
                // A phone that is away says the same every few seconds.
                if error != last {
                    eprintln!("{error}");
                }
                last = error;
            }
            sleep(RETRY).await;
        }
    };
    tokio::select! {
        _ = reader => {}
        () = phone => {}
    }
}

async fn share(
    pairing: &RpPairingFile,
    state: &mut State,
    copies: &mut watch::Receiver<Option<Clip>>,
    session: &mut OwnedWriteHalf,
) -> Result<()> {
    let tunnel = Tunnel::open(pairing).await?;
    if !tunnel.has(pasteboard::SERVICE) {
        eprintln!("The phone needs the developer image.");
        std::process::exit(NEEDS_MOUNT);
    }
    let mut phone = timeout(TRANSFER, Pasteboard::open(tunnel, state.seen.clone())).await??;
    eprintln!("Connected to the phone.");
    let mut look = true;
    loop {
        if copies.has_changed()? {
            state.unsent = copies.borrow_and_update().clone().and_then(for_phone);
        }
        if look {
            if let Some(clip) = timeout(TRANSFER, phone.read()).await.context("reading")??
                && state.is_news(&clip)
            {
                wire::send(session, &clip).await?;
            }
            // Also for a private copy, which must not be replaced by an older one.
            if state.seen.is_some() && state.seen != phone.seen() {
                state.unsent = None;
            }
            state.seen = phone.seen();
        }
        if let Some(clip) = &state.unsent {
            timeout(TRANSFER, phone.write(clip))
                .await
                .context("sending")??;
            state.unsent = None;
            state.seen = phone.seen();
        }
        // No regular checks: they would wake a sleeping phone, or lose it.
        look = tokio::select! {
            changed = copies.changed() => changed.map(|()| false)?,
            changed = phone.changes.changed() => changed.map(|()| true).context("the phone hung up")?,
        };
    }
}

fn for_phone(clip: Clip) -> Option<Clip> {
    match clip {
        Clip::Image(bytes) => decode::png(&bytes).map(Clip::Image),
        Clip::Text(text) => (!text.is_empty()).then_some(Clip::Text(text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_that_made_it_is_not_news() {
        let clip = |text: &str| Clip::Text(text.into());
        let mut state = State::default();
        assert!(state.is_news(&clip("phone")));
        state.unsent = Some(clip("desktop"));
        assert!(!state.is_news(&clip("desktop")));
        assert_eq!(state.unsent, None);
        state.unsent = Some(clip("desktop"));
        assert!(state.is_news(&clip("phone")));
        assert_eq!(state.unsent, None);
    }
}
