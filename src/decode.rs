//! Turns what a phone or an app copied into plain text or one PNG.
use crate::wire::{Clip, LIMIT};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use plist::Value;
use std::io::Cursor;

const PIXELS: u64 = 60_000_000;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, PartialEq)]
pub enum Decoded {
    Clip(Clip),
    /// Nothing to share, or marked as private.
    Nothing,
    /// The phone has not sent all of it yet.
    Incomplete,
}

fn is_private(name: &str) -> bool {
    matches!(
        name,
        "org.nspasteboard.ConcealedType"
            | "org.nspasteboard.TransientType"
            // Came from another Apple device, which shares it itself.
            | "com.apple.is-remote-clipboard"
    )
}

pub fn decode(board: &Value) -> Decoded {
    let items = board
        .as_dictionary()
        .and_then(|board| board.get("items"))
        .and_then(Value::as_array);
    let (mut lines, mut picture, mut missing) = (Vec::new(), None, false);
    for item in items.into_iter().flatten().filter_map(Value::as_dictionary) {
        let data = item.get("data").and_then(Value::as_dictionary);
        let types = item.get("types").and_then(Value::as_array);
        let (mut text, mut found, mut empty) = (None, false, false);
        for name in types.into_iter().flatten().filter_map(Value::as_string) {
            if is_private(name) {
                return Decoded::Nothing;
            }
            let bytes = data
                .and_then(|data| data.get(name))
                .and_then(Value::as_dictionary)
                .and_then(|entry| entry.get("data"))
                .and_then(Value::as_data)
                .filter(|bytes| !bytes.is_empty());
            let Some(bytes) = bytes else {
                empty = true;
                continue;
            };
            if text.is_none() {
                text = plain_text(name, bytes);
            }
            if picture.is_none() {
                picture = png(bytes);
            }
            found |= text.is_some() || picture.is_some();
        }
        missing |= empty && !found;
        lines.extend(text);
    }
    let text = lines.join("\n");
    // Notes puts an object replacement character where a picture was.
    let has_text = !text
        .trim_matches(|c: char| c == '\u{fffc}' || c.is_whitespace())
        .is_empty();
    match (has_text, picture) {
        (true, _) if text.len() <= LIMIT => Decoded::Clip(Clip::Text(text)),
        (_, Some(png)) => Decoded::Clip(Clip::Image(png)),
        _ if missing => Decoded::Incomplete,
        _ => Decoded::Nothing,
    }
}

fn plain_text(name: &str, bytes: &[u8]) -> Option<String> {
    if !matches!(
        name,
        "public.utf8-plain-text"
            | "public.plain-text"
            | "public.text"
            | "public.url"
            | "public.utf16-plain-text"
            | "public.utf16-external-plain-text"
    ) {
        return None;
    }
    let text = if name.starts_with("public.utf16") || bytes.starts_with(&[0xff, 0xfe]) {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        String::from_utf16(&units).ok()?
    } else {
        String::from_utf8(bytes.to_vec()).ok()?
    };
    let text = text.trim_start_matches('\u{feff}');
    // Some apps put a property list under a text type.
    let binary = text.chars().any(|c| c.is_control() && !c.is_whitespace());
    (!binary && !text.starts_with("bplist00") && !text.is_empty()).then(|| text.to_owned())
}

pub fn png(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(PNG) {
        return (bytes.len() <= LIMIT).then(|| bytes.to_vec());
    }
    let image = if bytes.get(4..8) == Some(b"ftyp") {
        heif(bytes)?
    } else {
        let mut decoder = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_decoder()
            .ok()?;
        let (width, height) = decoder.dimensions();
        if u64::from(width) * u64::from(height) > PIXELS {
            return None;
        }
        let orientation = decoder.orientation().ok();
        let mut image = DynamicImage::from_decoder(decoder).ok()?;
        if let Some(orientation) = orientation {
            image.apply_orientation(orientation);
        }
        image
    };
    encode(image, LIMIT)
}

/// Halves a picture until its PNG fits: a 48-megapixel photo would not.
fn encode(mut image: DynamicImage, limit: usize) -> Option<Vec<u8>> {
    loop {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).ok()?;
        if out.get_ref().len() <= limit {
            return Some(out.into_inner());
        }
        let (width, height) = (image.width() / 2, image.height() / 2);
        if width == 0 || height == 0 {
            return None;
        }
        image = image.thumbnail_exact(width, height);
    }
}

/// What the iPhone's camera makes.
fn heif(bytes: &[u8]) -> Option<DynamicImage> {
    use libheif_rs::{ColorSpace, HeifContext, LibHeif, RgbChroma};
    let context = HeifContext::read_from_bytes(bytes).ok()?;
    let handle = context.primary_image_handle().ok()?;
    if u64::from(handle.width()) * u64::from(handle.height()) > PIXELS {
        return None;
    }
    let image = LibHeif::new()
        .decode(&handle, ColorSpace::Rgb(RgbChroma::Rgba), None)
        .ok()?;
    let plane = image.planes().interleaved?;
    let mut pixels = Vec::new();
    for row in plane.data.chunks_exact(plane.stride) {
        pixels.extend_from_slice(row.get(..plane.width as usize * 4)?);
    }
    RgbaImage::from_raw(plane.width, plane.height, pixels).map(DynamicImage::ImageRgba8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plist::Dictionary;

    fn board(items: &[&[(&str, &[u8])]]) -> Value {
        let items = items.iter().map(|types| {
            let mut data = Dictionary::new();
            for (name, bytes) in *types {
                let mut entry = Dictionary::new();
                entry.insert("data".into(), Value::Data(bytes.to_vec()));
                data.insert((*name).into(), Value::Dictionary(entry));
            }
            let mut item = Dictionary::new();
            item.insert(
                "types".into(),
                Value::Array(types.iter().map(|(name, _)| (*name).into()).collect()),
            );
            item.insert("data".into(), Value::Dictionary(data));
            Value::Dictionary(item)
        });
        let mut board = Dictionary::new();
        board.insert("items".into(), Value::Array(items.collect()));
        Value::Dictionary(board)
    }

    fn picture(format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(3, 2)
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    fn text(s: &str) -> Decoded {
        Decoded::Clip(Clip::Text(s.into()))
    }

    #[test]
    fn text_in_its_usual_forms() {
        assert_eq!(
            decode(&board(&[&[("public.utf8-plain-text", "λ".as_bytes())]])),
            text("λ")
        );
        assert_eq!(
            decode(&board(&[&[("public.utf16-plain-text", b"A\0")]])),
            text("A")
        );
        let two: &[&[(&str, &[u8])]] = &[&[("public.text", b"a")], &[("public.url", b"b")]];
        assert_eq!(decode(&board(two)), text("a\nb"));
        assert_eq!(
            decode(&board(&[&[("public.text", b"bplist00x")]])),
            Decoded::Nothing
        );
        assert_eq!(decode(&board(&[])), Decoded::Nothing);
        assert_eq!(decode(&Value::Boolean(true)), Decoded::Nothing);
    }

    #[test]
    fn private_copies_stay_on_the_phone() {
        for mark in [
            "org.nspasteboard.ConcealedType",
            "com.apple.is-remote-clipboard",
        ] {
            let items: &[(&str, &[u8])] = &[("public.text", b"secret"), (mark, b"")];
            assert_eq!(decode(&board(&[items])), Decoded::Nothing);
        }
    }

    #[test]
    fn pictures_become_png() {
        let png_file = picture(ImageFormat::Png);
        let copied = decode(&board(&[&[
            ("public.png", &png_file),
            ("public.text", "\u{fffc}".as_bytes()),
        ]]));
        assert_eq!(copied, Decoded::Clip(Clip::Image(png_file)));
        assert!(png(&picture(ImageFormat::Jpeg)).unwrap().starts_with(PNG));
        assert_eq!(png(b"\0\0\0\x18ftypheic broken"), None);
        assert_eq!(png(b"text"), None);
    }

    #[test]
    fn large_pictures_are_scaled_down() {
        let noise = image::RgbImage::from_fn(64, 32, |x, y| {
            image::Rgb([x * 97 + y * 57, x * 31 + y * 193, x * y * 11].map(|v| v as u8))
        });
        let whole = encode(noise.clone().into(), LIMIT).unwrap();
        let small = encode(noise.into(), whole.len() - 1).unwrap();
        let size = |png: &[u8]| {
            let image = image::load_from_memory(png).unwrap();
            (image.width(), image.height())
        };
        assert_eq!((size(&whole), size(&small)), ((64, 32), (32, 16)));
    }

    #[test]
    fn waits_only_for_what_is_needed() {
        assert_eq!(
            decode(&board(&[&[("public.heic", b"")]])),
            Decoded::Incomplete
        );
        let enough: &[(&str, &[u8])] = &[("public.html", b""), ("public.text", b"ok")];
        assert_eq!(decode(&board(&[enough])), text("ok"));
    }
}
