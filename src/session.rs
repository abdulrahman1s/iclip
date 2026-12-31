//! Connects the desktop's clipboard to the bridge. Knows nothing of the phone.
use crate::wire::{self, Clip, LIMIT};
use anyhow::{Context, Result};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::Path,
    time::Duration,
};
use tokio::{net::UnixStream, sync::watch, time::sleep};
use wl_clipboard_rs::{
    copy::{MimeSource, MimeType, Options, Source},
    paste::Seat,
    watch::{ClipboardEvent, ClipboardType, Watcher},
};

/// Marks what came from the phone, so that it is not sent back.
const FROM_PHONE: &str = "application/x-iclip";
const PASSWORD: &str = "x-kde-passwordManagerHint";
const TEXT: [&str; 4] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain;charset=UTF-8",
    "text/plain",
];
const IMAGES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/bmp",
    "image/tiff",
];

/// The type to read, or `None` to leave a copy alone.
fn wanted(offered: &[String]) -> Option<&'static str> {
    if offered
        .iter()
        .any(|name| name == FROM_PHONE || name == PASSWORD)
    {
        return None;
    }
    TEXT.into_iter()
        .chain(IMAGES)
        .find(|name| offered.iter().any(|offer| offer == name))
}

fn watch_desktop(mut watcher: Watcher, copied: &watch::Sender<Option<Clip>>) -> Result<()> {
    // The first event is what was copied before the start.
    watcher.next_event()?;
    while let Some(event) = watcher.next_event()? {
        let ClipboardEvent::Changed {
            mime_types,
            mut offer,
            ..
        } = event
        else {
            continue;
        };
        let Some(name) = wanted(&mime_types) else {
            continue;
        };
        let mut bytes = Vec::new();
        let read = offer
            .receive(name)
            .map(|pipe| pipe.take(LIMIT as u64 + 1).read_to_end(&mut bytes));
        if !matches!(read, Ok(Ok(1..=LIMIT))) {
            continue;
        }
        let clip = if name.starts_with("image/") {
            Clip::Image(bytes)
        } else if let Ok(text) = String::from_utf8(bytes) {
            Clip::Text(text)
        } else {
            continue;
        };
        copied.send_replace(Some(clip));
    }
    anyhow::bail!("the compositor closed the clipboard")
}

fn publish(clip: &Clip) -> Result<()> {
    let (mime_type, bytes) = match clip {
        Clip::Text(text) => (MimeType::Text, text.as_bytes()),
        Clip::Image(png) => (MimeType::Specific("image/png".into()), png.as_slice()),
    };
    let sources = vec![
        MimeSource {
            mime_type,
            source: Source::Bytes(bytes.into()),
        },
        MimeSource {
            mime_type: MimeType::Specific(FROM_PHONE.into()),
            source: Source::Bytes(b"1".as_slice().into()),
        },
    ];
    Ok(Options::new().copy_multi(sources)?)
}

fn digest(clip: &Clip) -> u64 {
    let mut hasher = DefaultHasher::new();
    clip.hash(&mut hasher);
    hasher.finish()
}

pub async fn run(socket: &Path) -> Result<()> {
    let watcher = Watcher::new(ClipboardType::Regular, Seat::Unspecified)?;
    let (copied, mut copies) = watch::channel(None);
    std::thread::spawn(move || {
        let result = watch_desktop(watcher, &copied);
        eprintln!("{result:?}");
        std::process::exit(1);
    });
    let mut wait = 5;
    loop {
        match UnixStream::connect(socket).await {
            Ok(bridge) => {
                let connected = std::time::Instant::now();
                if let Err(error) = exchange(bridge, &mut copies).await {
                    eprintln!("{error:#}");
                }
                if connected.elapsed() > Duration::from_secs(60) {
                    wait = 5;
                }
            }
            Err(error) => eprintln!("bridge: {error}"),
        }
        sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(300);
    }
}

async fn exchange(bridge: UnixStream, copies: &mut watch::Receiver<Option<Clip>>) -> Result<()> {
    let (mut from, mut to) = bridge.into_split();
    copies.mark_unchanged();
    // A clipboard manager may offer a copy again without our mark.
    let shared = std::sync::atomic::AtomicU64::new(0);
    let order = std::sync::atomic::Ordering::Relaxed;
    let receive = async {
        while let Some(clip) = wire::receive(&mut from).await? {
            shared.store(digest(&clip), order);
            tokio::task::spawn_blocking(move || publish(&clip))
                .await?
                .context("setting the clipboard")?;
        }
        anyhow::bail!("the bridge closed the connection")
    };
    let send = async {
        loop {
            copies.changed().await?;
            let clip = copies.borrow_and_update().clone();
            if let Some(clip) = clip
                && shared.swap(digest(&clip), order) != digest(&clip)
            {
                wire::send(&mut to, &clip).await?;
            }
        }
    };
    tokio::select! {
        result = receive => result,
        result = send => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choose(offered: &[&str]) -> Option<&'static str> {
        wanted(
            &offered
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn passwords_and_echoes_are_left_alone() {
        assert_eq!(choose(&["text/plain", PASSWORD]), None);
        assert_eq!(choose(&["image/png", FROM_PHONE]), None);
        assert_eq!(choose(&["text/uri-list"]), None);
        assert_eq!(choose(&["image/png", "text/plain"]), Some("text/plain"));
        assert_eq!(choose(&["image/jpeg", "image/png"]), Some("image/png"));
    }
}
