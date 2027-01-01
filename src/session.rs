//! Connects the desktop's clipboard to the bridge. Knows nothing of the phone.
use crate::wire::{self, Clip, LIMIT};
use anyhow::{Context, Result};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    os::unix::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{net::UnixStream, sync::watch, time::sleep};
use wl_clipboard_rs::{
    copy::{MimeSource, MimeType, Options, Source},
    paste::Seat,
    watch::{ClipboardEvent, ClipboardType, Offer, Watcher},
};

/// Marks what came from the phone, so that it is not sent back.
const FROM_PHONE: &str = "application/x-iclip";
const PASSWORD: &str = "x-kde-passwordManagerHint";
const FILES: &str = "text/uri-list";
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

/// What the bridge can decode, by the name of the file.
const PICTURES: [&str; 10] = [
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "heic", "heif",
];

fn is_private(offered: &[String]) -> bool {
    offered
        .iter()
        .any(|name| name == FROM_PHONE || name == PASSWORD)
}

/// The type to read, or `None` to leave a copy alone. The text that comes with
/// copied files is only their path, which is of no use on a phone.
fn wanted(offered: &[String], files: bool) -> Option<&'static str> {
    let text = if files { &[][..] } else { &TEXT[..] };
    text.iter()
        .chain(&IMAGES)
        .copied()
        .find(|name| offered.iter().any(|offer| offer == name))
}

/// The files in a `text/uri-list`, which may also hold links to websites.
fn files(list: &str) -> Vec<PathBuf> {
    list.lines()
        .filter_map(|line| {
            let link = line.trim().strip_prefix("file://")?;
            let path = link.strip_prefix("localhost").unwrap_or(link);
            // Anything else names another computer.
            path.starts_with('/').then(|| {
                let path: Vec<u8> = percent_encoding::percent_decode_str(path).collect();
                PathBuf::from(OsString::from_vec(path))
            })
        })
        .collect()
}

fn is_picture(file: &Path) -> bool {
    file.extension()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            PICTURES
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known))
        })
}

fn read_picture(file: &Path) -> Result<Vec<u8>> {
    // Opening a pipe would wait for its other end.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(file)?;
    anyhow::ensure!(file.metadata()?.is_file(), "not a file");
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= LIMIT, "too large to share");
    Ok(bytes)
}

/// `None` if it is empty, too large, or the app did not hand it over.
fn receive(offer: &mut Offer, name: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let pipe = offer.receive(name).ok()?;
    pipe.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    (1..=LIMIT).contains(&bytes.len()).then_some(bytes)
}

fn copied_clip(offered: &[String], offer: &mut Offer) -> Option<Clip> {
    if is_private(offered) {
        return None;
    }
    let files = if offered.iter().any(|name| name == FILES) {
        let list = receive(offer, FILES).unwrap_or_default();
        files(&String::from_utf8_lossy(&list))
    } else {
        Vec::new()
    };
    // The phone's clipboard is given one picture at a time.
    if let Some(file) = files.iter().find(|file| is_picture(file)) {
        match read_picture(file) {
            Ok(bytes) => return Some(Clip::Image(bytes)),
            Err(error) => eprintln!("copied picture: {error:#}"),
        }
    }
    let name = wanted(offered, !files.is_empty())?;
    let bytes = receive(offer, name)?;
    if name.starts_with("image/") {
        Some(Clip::Image(bytes))
    } else {
        String::from_utf8(bytes).ok().map(Clip::Text)
    }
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
        if let Some(clip) = copied_clip(&mime_types, &mut offer) {
            copied.send_replace(Some(clip));
        }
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

    fn names(offered: &[&str]) -> Vec<String> {
        offered.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn passwords_and_echoes_are_left_alone() {
        assert!(is_private(&names(&["text/plain", PASSWORD])));
        assert!(is_private(&names(&["image/png", FROM_PHONE])));
        assert!(!is_private(&names(&["text/plain"])));
    }

    #[test]
    fn the_most_useful_type_is_chosen() {
        let both = names(&["image/png", "text/plain"]);
        assert_eq!(wanted(&both, false), Some("text/plain"));
        // An image viewer: the text is the path.
        assert_eq!(wanted(&both, true), Some("image/png"));
        assert_eq!(wanted(&names(&["text/plain", FILES]), true), None);
        let images = names(&["image/jpeg", "image/png"]);
        assert_eq!(wanted(&images, false), Some("image/png"));
    }

    #[test]
    fn copied_files_are_found() {
        let list = "# comment\r\nfile:///a%20b/%CE%BB.JPG\r\nhttps://example.org/c.png\r\n";
        assert_eq!(files(list), [PathBuf::from("/a b/λ.JPG")]);
        assert_eq!(files("file://localhost/a.png"), [PathBuf::from("/a.png")]);
        assert!(files("/no/link.png\nfile://server/a.png").is_empty());
        assert!(is_picture(Path::new("/a b/λ.JPG")));
        assert!(!is_picture(Path::new("/png")));
        assert!(!is_picture(Path::new("/notes.txt")));
        assert!(read_picture(Path::new("/")).is_err());
    }
}
