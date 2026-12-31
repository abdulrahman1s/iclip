//! The phone's clipboard. Reads only what changed since the last look.
use crate::{
    decode::{self, Decoded},
    tunnel::Tunnel,
    wire::Clip,
};
use anyhow::{Context, Result, ensure};
use idevice::{
    ReadWrite, RemoteXpcClient,
    notification_proxy::RemoteNotificationProxyClient,
    xpc,
    xpc::{Dictionary, XPCObject},
};
use plist::Value;
use tokio::{sync::watch, task::JoinSet};

pub const SERVICE: &str = "com.apple.coredevice.pasteboardservice";
const CHANGED: &str = "com.apple.pasteboard.notify.changed";

pub struct Pasteboard {
    client: RemoteXpcClient<Box<dyn ReadWrite>>,
    seen: Option<Value>,
    pub changes: watch::Receiver<()>,
    // Stops the reader below when dropped.
    _reader: JoinSet<()>,
    // Closes every connection above when dropped.
    _tunnel: Tunnel,
}

/// Changes with every copy.
fn revision(board: &Value) -> Option<Value> {
    let metadata = board.as_dictionary()?.get("metadata")?;
    metadata.as_dictionary()?.get("changeCount")?;
    Some(metadata.clone())
}

impl Pasteboard {
    /// `known` is the last revision seen in an earlier connection: `read` then
    /// returns what was copied since. Without it, only later copies count.
    pub async fn open(mut tunnel: Tunnel, known: Option<Value>) -> Result<Self> {
        let mut notifications: RemoteNotificationProxyClient<Box<dyn ReadWrite>> =
            tunnel.service().await?;
        notifications.observe_notification(CHANGED).await?;
        let (changed, changes) = watch::channel(());
        let mut reader = JoinSet::new();
        // Its own task: a half-read notification must not be cancelled.
        reader.spawn(async move {
            while let Ok(name) = notifications.receive_notification().await {
                if name == CHANGED && changed.send(()).is_err() {
                    break;
                }
            }
        });
        let client = tunnel.xpc(SERVICE).await?;
        let mut board = Self {
            client,
            seen: known,
            changes,
            _reader: reader,
            _tunnel: tunnel,
        };
        if board.seen.is_none() {
            board.seen = board.current().await?;
        }
        Ok(board)
    }

    async fn pull(&mut self, policy: &str) -> Result<Option<Value>> {
        let mut data = Dictionary::new();
        data.insert(policy.into(), XPCObject::Dictionary(Dictionary::new()));
        let request = xpc!({
            "command": "PULL",
            "pasteboardName": "general",
            "dataPolicy": XPCObject::Dictionary(data)
        });
        self.client.send_object(request, true).await?;
        let mut reply = self
            .client
            .recv()
            .await?
            .into_dictionary()
            .context("invalid reply")?;
        // iOS refuses confidential copies.
        if reply.contains_key("error") {
            return Ok(None);
        }
        let board = reply.remove("pasteboard").context("no pasteboard")?;
        ensure!(revision(&board).is_some(), "no pasteboard revision");
        Ok(Some(board))
    }

    pub fn seen(&self) -> Option<Value> {
        self.seen.clone()
    }

    async fn current(&mut self) -> Result<Option<Value>> {
        Ok(self.pull("allPromised").await?.as_ref().and_then(revision))
    }

    pub async fn read(&mut self) -> Result<Option<Clip>> {
        if self.current().await? == self.seen {
            return Ok(None);
        }
        for policy in ["promiseSecondary", "allResolved"] {
            let Some(board) = self.pull(policy).await? else {
                return Ok(None);
            };
            self.seen = revision(&board);
            match tokio::task::spawn_blocking(move || decode::decode(&board)).await? {
                Decoded::Clip(clip) => return Ok(Some(clip)),
                Decoded::Nothing => return Ok(None),
                Decoded::Incomplete => {}
            }
        }
        Ok(None)
    }

    pub async fn write(&mut self, clip: &Clip) -> Result<()> {
        let (types, bytes): (&[&str], &[u8]) = match clip {
            Clip::Text(text) => (
                &["public.utf8-plain-text", "public.plain-text", "public.text"],
                text.as_bytes(),
            ),
            Clip::Image(png) => (&["public.png"], png),
        };
        let mut data = Dictionary::new();
        for name in types {
            data.insert((*name).into(), xpc!({ "data": bytes }));
        }
        let request = xpc!({
            "command": "SET",
            "pasteboardName": "general",
            "items": [{ "types": types.to_vec(), "data": XPCObject::Dictionary(data) }],
            "sourceMetadata": XPCObject::Null
        });
        self.client.send_object(request, true).await?;
        let reply = self.client.recv().await?;
        // Our own copy is not news.
        self.seen = reply
            .as_dictionary()
            .and_then(|reply| reply.get("pasteboard"))
            .and_then(revision);
        ensure!(self.seen.is_some(), "the phone refused the copy");
        Ok(())
    }
}
