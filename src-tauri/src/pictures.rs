//! Pictures in chat. The user pastes, drops or picks pictures, and they go to Claude with the
//! message. Big screenshots are shrunk to the size Claude reads (1568 px on the long side), and each
//! one is saved in the profile's pictures folder so the chat can show it again later.

use std::io::Cursor;

use base64::Engine as _;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::profiles::{self, Profiles};

/// Claude reads pictures up to this size on the long side; bigger ones only cost more.
const LONGEST: u32 = 1568;
/// Most pictures in one message.
const MOST: usize = 10;

/// The pictures of one message, ready to send.
#[derive(Default)]
pub struct Prepared {
    /// Image blocks for Claude.
    pub blocks: Vec<Value>,
    /// Where each picture was saved, for the chat to show.
    pub paths: Vec<String>,
}

impl Prepared {
    /// The message content: just the words, or the pictures and then the words.
    pub fn content(&self, text: &str) -> Value {
        if self.blocks.is_empty() {
            return json!(text);
        }
        let mut content = self.blocks.clone();
        if !text.trim().is_empty() {
            content.push(json!({ "type": "text", "text": text }));
        }
        Value::Array(content)
    }
}

/// Shrink, save and encode the pictures (data URLs from the window).
pub fn prepare(app: &AppHandle, pictures: &[String]) -> Result<Prepared, String> {
    let mut out = Prepared::default();
    if pictures.is_empty() {
        return Ok(out);
    }
    if pictures.len() > MOST {
        return Err(format!("Send up to {MOST} pictures at a time."));
    }
    let profile = app.state::<Profiles>().current(app).ok_or("Please sign in first.")?;
    let dir = profiles::profile_dir(app, &profile.id)?.join("pictures");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    for (i, url) in pictures.iter().enumerate() {
        let (kind, data) = url
            .strip_prefix("data:")
            .and_then(|rest| rest.split_once(";base64,"))
            .ok_or("That picture couldn't be read.")?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "That picture couldn't be read.")?;
        let (bytes, kind) = shrink(bytes, kind)?;
        let ext = match kind.as_str() {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => "png",
        };
        let path = dir.join(format!("p{:x}{i}.{ext}", nanos()));
        std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
        out.blocks.push(json!({
            "type": "image",
            "source": { "type": "base64", "media_type": kind, "data": base64::engine::general_purpose::STANDARD.encode(&bytes) },
        }));
        out.paths.push(path.to_string_lossy().into_owned());
    }
    Ok(out)
}

/// PNG and JPG pictures are shrunk to what Claude reads; GIF and WebP pass through as they are.
pub(crate) fn shrink(bytes: Vec<u8>, kind: &str) -> Result<(Vec<u8>, String), String> {
    match kind {
        "image/png" | "image/jpeg" | "image/jpg" => {}
        "image/gif" | "image/webp" if bytes.len() <= 3_500_000 => return Ok((bytes, kind.to_string())),
        "image/gif" | "image/webp" => return Err("That picture is too big: save it as PNG or JPG and try again.".into()),
        _ => return Err("Arcmin can send PNG, JPG, GIF and WebP pictures.".into()),
    }
    let picture = image::load_from_memory(&bytes).map_err(|_| "That picture couldn't be read.")?;
    let (w, h) = (picture.width(), picture.height());
    let picture = if w.max(h) > LONGEST {
        let scale = LONGEST as f64 / w.max(h) as f64;
        let (nw, nh) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
        picture.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    let mut png = Vec::new();
    picture.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    if png.len() <= 3_500_000 {
        return Ok((png, "image/png".into()));
    }
    // A big photo: JPG keeps it small enough to send.
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85)
        .encode_image(&picture.to_rgb8())
        .map_err(|e| e.to_string())?;
    Ok((jpg, "image/jpeg".into()))
}

fn nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}
