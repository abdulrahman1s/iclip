//! What crosses between the bridge and the session: a kind, a length, the bytes.
use anyhow::{Context, Result, bail, ensure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const LIMIT: usize = 32 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Clip {
    Text(String),
    /// PNG from the bridge, any format from the session: only the bridge decodes.
    Image(Vec<u8>),
}

pub async fn send(to: &mut (impl AsyncWrite + Unpin), clip: &Clip) -> Result<()> {
    let (kind, bytes) = match clip {
        Clip::Text(text) => (b'T', text.as_bytes()),
        Clip::Image(image) => (b'I', image.as_slice()),
    };
    ensure!(bytes.len() <= LIMIT, "too large to share");
    to.write_u8(kind).await?;
    to.write_u32(bytes.len() as u32).await?;
    to.write_all(bytes).await?;
    Ok(to.flush().await?)
}

/// `None` when the other side has closed. Not cancel-safe: give it a task.
pub async fn receive(from: &mut (impl AsyncRead + Unpin)) -> Result<Option<Clip>> {
    let mut kind = [0];
    if from.read(&mut kind).await? == 0 {
        return Ok(None);
    }
    let length = from.read_u32().await? as usize;
    ensure!(length <= LIMIT, "message too large");
    let mut bytes = Vec::new();
    from.take(length as u64).read_to_end(&mut bytes).await?;
    ensure!(bytes.len() == length, "message cut short");
    Ok(Some(match kind[0] {
        b'T' => Clip::Text(String::from_utf8(bytes).context("text is not UTF-8")?),
        b'I' => Clip::Image(bytes),
        other => bail!("unknown kind {other}"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn clips_survive_the_trip() {
        for clip in [Clip::Text("λ\n".into()), Clip::Image(vec![0, 255, 7])] {
            let mut buffer = Vec::new();
            send(&mut buffer, &clip).await.unwrap();
            let mut reader = buffer.as_slice();
            assert_eq!(receive(&mut reader).await.unwrap(), Some(clip));
            assert_eq!(receive(&mut reader).await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn bad_messages_are_refused() {
        for bad in [
            &b"T\xff\xff\xff\xff"[..],
            b"T\x00\x00\x00\x05ab",
            b"T\x00\x00\x00\x01\xff",
            b"X\x00\x00\x00\x00",
        ] {
            assert!(receive(&mut &bad[..]).await.is_err());
        }
    }
}
