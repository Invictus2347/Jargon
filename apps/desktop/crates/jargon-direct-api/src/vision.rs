//! Native image validation and pinned image-token accounting. No renderer byte DTO.
use crate::{Error, ErrorCode, Result};
use jargon_compose::ImageEvidenceV2;
use zeroize::Zeroizing;
pub const IMAGE_ESTIMATOR_REVISION: &str =
    "openai-gpt41mini-20250414-patch32-6144-162pct-20260920-v1";
pub const IMAGE_PREPROCESSING_REVISION: &str = "jargon-screenshot-png-2048edge-2mp-v1";
pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_IMAGE_WIRE_BYTES: usize = 6 * 1024 * 1024;
/// OpenAI's patch rule: 32px patches, a 6144-patch budget, a 2048px longest edge and a 1.62
/// multiplier. Captures within 2MP and 2048px never need the provider's resize. One token is
/// added for rounding.
/// This is an admission bound, never a promise of billed usage or model quality.
pub fn image_token_upper_bound(width: u32, height: u32) -> Option<u32> {
    if width == 0
        || height == 0
        || width > 2048
        || height > 2048
        || u64::from(width) * u64::from(height) > 2_000_000
    {
        return None;
    }
    let patches = width.div_ceil(32).checked_mul(height.div_ceil(32))?;
    if patches > 6144 {
        return None;
    }
    patches
        .checked_mul(162)?
        .checked_add(99)?
        .checked_div(100)?
        .checked_add(1)
}
/// OpenAI's image check: the structural one, then a full decode that must match the metadata
/// and carry no animation.
pub fn validate_png(metadata: &ImageEvidenceV2, png: &[u8]) -> Result<u32> {
    let invalid = || Error::before(ErrorCode::UnsupportedModality);
    let tokens = image_token_upper_bound(metadata.width, metadata.height).ok_or_else(invalid)?;
    stripped_png(metadata, png)?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    let mut reader = decoder.read_info().map_err(|_| invalid())?;
    if reader.info().width != metadata.width
        || reader.info().height != metadata.height
        || reader.info().animation_control.is_some()
    {
        return Err(invalid());
    }
    let size = reader.output_buffer_size();
    if size > 16 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut decoded = Zeroizing::new(vec![0; size]);
    let output = reader.next_frame(&mut decoded).map_err(|_| invalid())?;
    if output.width != metadata.width || output.height != metadata.height {
        return Err(invalid());
    }
    reader.finish().map_err(|_| invalid())?;
    Ok(tokens)
}
/// Structural check of the native capture: a single stripped PNG whose header matches the typed
/// metadata. Capture emits only these chunks; anything else (EXIF, text, profiles, animation)
/// is refused so the provider never receives more than the pixels.
pub(crate) fn stripped_png(metadata: &ImageEvidenceV2, png: &[u8]) -> Result<()> {
    let invalid = || Error::before(ErrorCode::UnsupportedModality);
    if metadata.mime != "image/png"
        || metadata.preprocessing_revision != IMAGE_PREPROCESSING_REVISION
        || png.is_empty()
        || png.len() > MAX_IMAGE_BYTES
        || usize::try_from(metadata.byte_count).ok() != Some(png.len())
        || png.get(..8) != Some(&b"\x89PNG\r\n\x1a\n"[..])
    {
        return Err(invalid());
    }
    let mut cursor = 8usize;
    let mut first = true;
    let mut ended = false;
    while cursor < png.len() {
        let length = u32::from_be_bytes(
            png.get(cursor..cursor + 4)
                .ok_or_else(invalid)?
                .try_into()
                .map_err(|_| invalid())?,
        ) as usize;
        let kind = png.get(cursor + 4..cursor + 8).ok_or_else(invalid)?;
        if !matches!(kind, b"IHDR" | b"IDAT" | b"IEND" | b"PLTE" | b"tRNS")
            || (first != (kind == b"IHDR"))
        {
            return Err(invalid());
        }
        if first {
            let header = png.get(cursor + 8..cursor + 16).ok_or_else(invalid)?;
            let width = u32::from_be_bytes(header[..4].try_into().map_err(|_| invalid())?);
            let height = u32::from_be_bytes(header[4..].try_into().map_err(|_| invalid())?);
            if width != metadata.width || height != metadata.height {
                return Err(invalid());
            }
            first = false;
        }
        cursor = cursor
            .checked_add(length)
            .and_then(|v| v.checked_add(12))
            .filter(|v| *v <= png.len())
            .ok_or_else(invalid)?;
        if kind == b"IEND" {
            ended = true;
            break;
        }
    }
    if !ended || cursor != png.len() {
        return Err(invalid());
    }
    Ok(())
}
