//! Native-owned, bounded, memory-only screenshot evidence. Renderer supplies IDs and crop geometry only.
use crate::{
    dictation::DictationKey,
    image_native::BoundSource,
    model_capabilities::{
        AvailabilityFacts, FeatureStage, FrozenFeaturePermit, ModelCapabilityProfile, ModelFeature,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use ts_rs::TS;
use zeroize::{Zeroize, Zeroizing};
const FRESHNESS: Duration = Duration::from_secs(30);
const LIFETIME: Duration = Duration::from_secs(60);
const CAPTURE_DEADLINE: Duration = Duration::from_millis(1500);
const MAX_BYTES: usize = 4 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ImageError {
    Unavailable,
    CapabilityDenied,
    SourceDenied,
    SourceChanged,
    CaptureFailed,
    Deadline,
    Expired,
    Cancelled,
    InvalidCrop,
    ImageTooLarge,
    PreviewRequired,
    ImageConsentRequired,
    IdentityChanged,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    pub fn validate(&self) -> Result<(), ImageError> {
        if ![self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f64::is_finite)
            || self.width <= 0.0
            || self.height <= 0.0
            || self.width > 100_000.0
            || self.height > 100_000.0
        {
            Err(ImageError::InvalidCrop)
        } else {
            Ok(())
        }
    }
    pub fn pixels(&self, window: Rect, width: u32, height: u32) -> Result<PixelCrop, ImageError> {
        self.validate()?;
        window.validate()?;
        if self.x < window.x
            || self.y < window.y
            || self.x + self.width > window.x + window.width
            || self.y + self.height > window.y + window.height
            || width == 0
            || height == 0
        {
            return Err(ImageError::InvalidCrop);
        }
        let x = ((self.x - window.x) * f64::from(width) / window.width).floor() as u32;
        let y = ((self.y - window.y) * f64::from(height) / window.height).floor() as u32;
        let right = (((self.x + self.width - window.x) * f64::from(width) / window.width).ceil()
            as u32)
            .min(width);
        let bottom =
            (((self.y + self.height - window.y) * f64::from(height) / window.height).ceil() as u32)
                .min(height);
        if x >= right || y >= bottom {
            return Err(ImageError::InvalidCrop);
        }
        Ok(PixelCrop {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct PixelCrop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, PartialEq)]
pub struct SourceProof {
    pub window_id: u32,
    pub pid: i32,
    pub bundle: String,
    pub app_version: String,
    pub os_version: String,
    pub bounds: Rect,
    pub display_ids: Vec<u32>,
}
#[derive(Clone)]
pub struct SourceAdmission {
    bundle: String,
    app_version: String,
    os_version: String,
    /// Any ordinary app; the exact fields above are then unused.
    open: bool,
}
impl SourceAdmission {
    /// Native reviewed capture-source qualification, never a renderer allow boolean.
    pub fn reviewed(
        bundle: String,
        app_version: String,
        os_version: String,
    ) -> Result<Self, ImageError> {
        if [&bundle, &app_version, &os_version]
            .into_iter()
            .any(|s| s.is_empty() || s.len() > 255 || s.chars().any(char::is_control))
        {
            return Err(ImageError::SourceDenied);
        }
        Ok(Self {
            bundle,
            app_version,
            os_version,
            open: false,
        })
    }
    /// Functional default: the focused window of any app may be
    /// captured when the user asks, except secure contexts. The native binder
    /// separately refuses a focused password field.
    pub fn ordinary_apps() -> Self {
        Self {
            bundle: String::new(),
            app_version: String::new(),
            os_version: String::new(),
            open: true,
        }
    }
    pub(crate) fn admits(&self, source: &SourceProof) -> bool {
        if jargon_insertion::secure_sources::denied(&source.bundle) {
            return false;
        }
        self.open
            || (self.bundle == source.bundle
                && self.app_version == source.app_version
                && self.os_version == source.os_version)
    }
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct ImagePreview {
    pub image_id: String,
    pub session: DictationKey,
    pub width: u32,
    pub height: u32,
    pub byte_count: u32,
    pub mime: String,
    pub crop_points: Rect,
    pub pixels_per_point_x: f64,
    pub pixels_per_point_y: f64,
    pub remaining_ms: u32,
    pub source_app: String,
    pub preview_confirmed: bool,
}
/// Native private source fields and transient content hash must not enter provider metadata or diagnostics.
#[derive(Clone)]
pub struct ImageEvidence {
    pub image_id: String,
    pub session: DictationKey,
    pub source: SourceProof,
    pub crop_points: Rect,
    pub width: u32,
    pub height: u32,
    pub byte_count: u32,
    pub mime: &'static str,
    pub content_sha256: [u8; 32],
    pub preprocessing_revision: &'static str,
    pub captured: Instant,
    pub profile_id: String,
    pub profile_revision: u32,
    pub consent_revision: u32,
}
struct Pixels {
    rgba: Zeroizing<Vec<u8>>,
    png: Zeroizing<Vec<u8>>,
}
struct Captured {
    evidence: ImageEvidence,
    pixels: Arc<Mutex<Pixels>>,
    cancel: Arc<AtomicBool>,
    profile: ModelCapabilityProfile,
    capture_facts: AvailabilityFacts,
    source: Option<BoundSource>,
    confirmed: bool,
    dispatched: bool,
}
impl Drop for Captured {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(mut pixels) = self.pixels.lock() {
            pixels.rgba.zeroize();
            pixels.png.zeroize();
        }
    }
}
#[derive(Default)]
pub struct ImageBroker {
    image: Option<Captured>,
}
pub struct ImageAttachment {
    pub evidence: ImageEvidence,
    pixels: Arc<Mutex<Pixels>>,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
}
impl ImageAttachment {
    pub fn deadline(&self) -> Instant {
        self.deadline
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }
    /// Use only for bounded synchronous native request encoding. Transport must
    /// cancel by deadline and zero its owned body; do not retain an unbounded copy.
    pub fn with_encoded<T>(&self, operation: impl FnOnce(&[u8]) -> T) -> Result<T, ImageError> {
        if self.is_cancelled() {
            return Err(ImageError::Expired);
        }
        let pixels = self.pixels.lock().map_err(|_| ImageError::Cancelled)?;
        if self.is_cancelled() || pixels.png.is_empty() {
            return Err(ImageError::Expired);
        }
        Ok(operation(&pixels.png))
    }
}
impl Drop for ImageAttachment {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(mut p) = self.pixels.lock() {
            p.rgba.zeroize();
            p.png.zeroize();
        }
    }
}
struct BoundedPng(Zeroizing<Vec<u8>>);
impl std::io::Write for BoundedPng {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_BYTES {
            return Err(std::io::Error::other("image bound"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode(rgba: &[u8], width: u32, height: u32) -> Result<Zeroizing<Vec<u8>>, ImageError> {
    if width == 0
        || height == 0
        || width > 2048
        || height > 2048
        || u64::from(width) * u64::from(height) > 2_000_000
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err(ImageError::ImageTooLarge);
    }
    let mut bytes = BoundedPng(Zeroizing::new(Vec::new()));
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|_| ImageError::ImageTooLarge)?;
        writer
            .write_image_data(rgba)
            .map_err(|_| ImageError::ImageTooLarge)?;
    }
    if bytes.0.len() > MAX_BYTES {
        return Err(ImageError::ImageTooLarge);
    }
    Ok(bytes.0)
}
/// Area-averages RGBA pixels down to `nw` x `nh`. Each output pixel is the mean of the source box it
/// covers, so text stays legible and nothing is invented.
fn shrink(src: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Zeroizing<Vec<u8>> {
    let (w, h, nw, nh) = (w as u64, h as u64, nw as u64, nh as u64);
    let mut out = Zeroizing::new(vec![0u8; (nw * nh * 4) as usize]);
    for y in 0..nh {
        let y0 = y * h / nh;
        let y1 = ((y + 1) * h).div_ceil(nh).clamp(y0 + 1, h);
        for x in 0..nw {
            let x0 = x * w / nw;
            let x1 = ((x + 1) * w).div_ceil(nw).clamp(x0 + 1, w);
            let mut sum = [0u64; 4];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = ((yy * w + xx) * 4) as usize;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u64::from(src[i + channel]);
                    }
                }
            }
            let count = (y1 - y0) * (x1 - x0);
            let o = ((y * nw + x) * 4) as usize;
            for (channel, total) in sum.iter().enumerate() {
                out[o + channel] = (total / count) as u8;
            }
        }
    }
    out
}
/// Pixels, width, height and PNG of a window that fits the byte limit.
type Fitted = (Zeroizing<Vec<u8>>, u32, u32, Zeroizing<Vec<u8>>);
/// The pixels and their PNG, shrunk by a quarter per step (at most four steps) until the PNG fits
/// `max_bytes`. A window that already fits is untouched.
fn fit(
    rgba: Zeroizing<Vec<u8>>,
    width: u32,
    height: u32,
    max_bytes: usize,
) -> Result<Fitted, ImageError> {
    let (mut rgba, mut width, mut height) = (rgba, width, height);
    for step in 0..=4 {
        if let Ok(png) = encode(&rgba, width, height) {
            if png.len() <= max_bytes {
                return Ok((rgba, width, height, png));
            }
        }
        if step == 4 || width < 8 || height < 8 {
            break;
        }
        let (next_w, next_h) = (width * 3 / 4, height * 3 / 4);
        rgba = shrink(&rgba, width, height, next_w, next_h);
        (width, height) = (next_w, next_h);
    }
    Err(ImageError::ImageTooLarge)
}
/// The production screenshot encode (shrink until it fits, then PNG), exposed only so the
/// latency bench times the code that runs. Returns the width, height and PNG byte count.
#[doc(hidden)]
pub fn encode_for_bench(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    max_bytes: usize,
) -> Result<(u32, u32, Vec<u8>), ImageError> {
    fit(Zeroizing::new(rgba), width, height, max_bytes)
        .map(|(_, width, height, png)| (width, height, png.to_vec()))
}
impl ImageBroker {
    pub fn clear(&mut self) {
        self.image = None;
    }
    pub fn expire(&mut self, now: Instant) {
        if self.image.as_ref().is_some_and(|i| {
            now.saturating_duration_since(i.evidence.captured) >= LIFETIME
                || i.cancel.load(Ordering::Acquire)
        }) {
            self.clear();
        }
    }
    /// Root calls on its capture worker before overlay activation, with frozen
    /// native authority. Publish only after root revalidates its session generation.
    pub fn capture_native(
        &mut self,
        session: DictationKey,
        profile: &ModelCapabilityProfile,
        facts: &AvailabilityFacts,
        admissions: &[SourceAdmission],
        cancel: &AtomicBool,
    ) -> Result<ImagePreview, ImageError> {
        self.clear();
        if session.generation != facts.session_generation {
            return Err(ImageError::IdentityChanged);
        }
        if cancel.load(Ordering::Acquire) {
            return Err(ImageError::Cancelled);
        }
        let permit = FrozenFeaturePermit::admit(
            ModelFeature::ScreenshotUnderstanding,
            FeatureStage::Capture,
            Some(profile),
            facts,
        )
        .map_err(|_| ImageError::CapabilityDenied)?;
        let started = Instant::now();
        let source = BoundSource::bind()?;
        if !admissions.iter().any(|a| a.admits(source.proof())) {
            return Err(ImageError::SourceDenied);
        }
        let (rgba, width, height) = permit
            .run(Some(profile), facts, || {
                source.capture(
                    CAPTURE_DEADLINE
                        .saturating_sub(started.elapsed())
                        .as_millis() as u32,
                    cancel,
                )
            })
            .map_err(|_| ImageError::CapabilityDenied)??;
        if cancel.load(Ordering::Acquire) {
            return Err(ImageError::Cancelled);
        }
        if started.elapsed() > CAPTURE_DEADLINE {
            return Err(ImageError::Deadline);
        }
        self.install(
            session,
            profile,
            facts,
            source.proof().clone(),
            Some(source),
            rgba,
            width,
            height,
            started,
        )?;
        if started.elapsed() > CAPTURE_DEADLINE {
            self.clear();
            return Err(ImageError::Deadline);
        }
        self.preview(&session_key(&self.image)?, Instant::now())
    }
    #[allow(clippy::too_many_arguments)]
    fn install(
        &mut self,
        session: DictationKey,
        profile: &ModelCapabilityProfile,
        facts: &AvailabilityFacts,
        proof: SourceProof,
        source: Option<BoundSource>,
        rgba: Zeroizing<Vec<u8>>,
        width: u32,
        height: u32,
        captured: Instant,
    ) -> Result<(), ImageError> {
        proof.bounds.validate()?;
        let limits = profile
            .image_limits
            .as_ref()
            .ok_or(ImageError::CapabilityDenied)?;
        // A video frame or a photo does not compress: shrink it until it fits instead of
        // failing the Command on exactly the windows that most need the screenshot.
        let (rgba, width, height, png) = fit(rgba, width, height, limits.max_bytes as usize)?;
        if !limits.mime_types.iter().any(|mime| mime == "image/png")
            || png.len() > limits.max_bytes as usize
            || width.max(height) > limits.max_edge
            || u64::from(width) * u64::from(height) > u64::from(limits.max_pixels)
        {
            return Err(ImageError::ImageTooLarge);
        }
        let evidence = ImageEvidence {
            image_id: uuid::Uuid::new_v4().to_string(),
            session,
            source: proof.clone(),
            crop_points: proof.bounds,
            width,
            height,
            byte_count: png.len() as u32,
            mime: "image/png",
            content_sha256: Sha256::digest(&png).into(),
            preprocessing_revision: "jargon-screenshot-png-2048edge-2mp-v1",
            captured,
            profile_id: profile.id.clone(),
            profile_revision: profile.revision,
            consent_revision: 0,
        };
        self.image = Some(Captured {
            evidence,
            pixels: Arc::new(Mutex::new(Pixels { rgba, png })),
            cancel: Arc::new(AtomicBool::new(false)),
            profile: profile.clone(),
            capture_facts: facts.clone(),
            source,
            confirmed: false,
            dispatched: false,
        });
        Ok(())
    }
    fn current(
        &mut self,
        session: &DictationKey,
        id: Option<&str>,
        now: Instant,
    ) -> Result<&mut Captured, ImageError> {
        self.expire(now);
        let image = self.image.as_mut().ok_or(ImageError::Expired)?;
        if &image.evidence.session != session || id.is_some_and(|id| id != image.evidence.image_id)
        {
            return Err(ImageError::IdentityChanged);
        }
        Ok(image)
    }
    pub fn validate_edit(
        &mut self,
        session: &DictationKey,
        now: Instant,
    ) -> Result<(), ImageError> {
        if self.current(session, None, now)?.dispatched {
            Err(ImageError::Cancelled)
        } else {
            Ok(())
        }
    }
    pub fn rebase(
        &mut self,
        previous: &DictationKey,
        next: &DictationKey,
    ) -> Result<(), ImageError> {
        if previous.session_id != next.session_id
            || previous.generation != next.generation
            || next.revision_id <= previous.revision_id
        {
            return Err(ImageError::IdentityChanged);
        }
        let image = self.current(previous, None, Instant::now())?;
        if image.dispatched {
            return Err(ImageError::Cancelled);
        }
        image.evidence.session = next.clone();
        Ok(())
    }
    pub fn validate_source(
        &mut self,
        session: &DictationKey,
        id: &str,
        now: Instant,
    ) -> Result<(), ImageError> {
        let image = self.current(session, Some(id), now)?;
        if now.saturating_duration_since(image.evidence.captured) > FRESHNESS {
            return Err(ImageError::Expired);
        }
        if image.source.as_ref().is_some_and(|s| !s.verify()) {
            return Err(ImageError::SourceChanged);
        }
        Ok(())
    }
    pub fn preview(
        &mut self,
        session: &DictationKey,
        now: Instant,
    ) -> Result<ImagePreview, ImageError> {
        let image = self.current(session, None, now)?;
        let e = &image.evidence;
        Ok(ImagePreview {
            image_id: e.image_id.clone(),
            session: e.session.clone(),
            width: e.width,
            height: e.height,
            byte_count: e.byte_count,
            mime: "image/png".into(),
            crop_points: e.crop_points,
            pixels_per_point_x: f64::from(e.width) / e.crop_points.width,
            pixels_per_point_y: f64::from(e.height) / e.crop_points.height,
            remaining_ms: (LIFETIME
                .saturating_sub(now.saturating_duration_since(e.captured))
                .as_millis() as u32),
            source_app: e.source.bundle.clone(),
            preview_confirmed: image.confirmed,
        })
    }
    /// Native fetch by opaque ID. Root must validate authority before and after IPC serialization.
    pub fn preview_png(
        &mut self,
        session: &DictationKey,
        id: &str,
        now: Instant,
    ) -> Result<Zeroizing<Vec<u8>>, ImageError> {
        let image = self.current(session, Some(id), now)?;
        let p = image.pixels.lock().map_err(|_| ImageError::Cancelled)?;
        Ok(Zeroizing::new(p.png.to_vec()))
    }
    pub fn confirm_preview(
        &mut self,
        session: &DictationKey,
        id: &str,
        now: Instant,
    ) -> Result<(), ImageError> {
        let image = self.current(session, Some(id), now)?;
        if image.dispatched {
            return Err(ImageError::Cancelled);
        }
        image.confirmed = true;
        Ok(())
    }
    pub fn crop(
        &mut self,
        session: &DictationKey,
        id: &str,
        crop: PixelCrop,
        now: Instant,
    ) -> Result<ImagePreview, ImageError> {
        let image = self.current(session, Some(id), now)?;
        if image.dispatched {
            return Err(ImageError::Cancelled);
        }
        let e = &mut image.evidence;
        if crop.width == 0
            || crop.height == 0
            || crop.x.checked_add(crop.width).is_none_or(|n| n > e.width)
            || crop.y.checked_add(crop.height).is_none_or(|n| n > e.height)
        {
            return Err(ImageError::InvalidCrop);
        }
        let mut p = image.pixels.lock().map_err(|_| ImageError::Cancelled)?;
        let mut rgba = Zeroizing::new(Vec::with_capacity(
            crop.width as usize * crop.height as usize * 4,
        ));
        for row in crop.y..crop.y + crop.height {
            let start = (row as usize * e.width as usize + crop.x as usize) * 4;
            rgba.extend_from_slice(&p.rgba[start..start + crop.width as usize * 4]);
        }
        let png = encode(&rgba, crop.width, crop.height)?;
        let limits = image
            .profile
            .image_limits
            .as_ref()
            .ok_or(ImageError::CapabilityDenied)?;
        if png.len() > limits.max_bytes as usize {
            return Err(ImageError::ImageTooLarge);
        }
        let old = e.crop_points;
        e.crop_points = Rect {
            x: old.x + f64::from(crop.x) * old.width / f64::from(e.width),
            y: old.y + f64::from(crop.y) * old.height / f64::from(e.height),
            width: f64::from(crop.width) * old.width / f64::from(e.width),
            height: f64::from(crop.height) * old.height / f64::from(e.height),
        };
        e.width = crop.width;
        e.height = crop.height;
        e.image_id = uuid::Uuid::new_v4().to_string();
        e.byte_count = png.len() as u32;
        e.content_sha256 = Sha256::digest(&png).into();
        p.rgba = rgba;
        p.png = png;
        image.confirmed = false;
        drop(p);
        self.preview(session, now)
    }
    /// Separate image grant is represented by current native image_consent; text
    /// consent alone never admits. Return one attachment once; no recapture/retry.
    pub fn dispatch(
        &mut self,
        session: &DictationKey,
        id: &str,
        profile: &ModelCapabilityProfile,
        facts: &AvailabilityFacts,
        now: Instant,
    ) -> Result<ImageAttachment, ImageError> {
        let image = self.current(session, Some(id), now)?;
        if image.dispatched {
            return Err(ImageError::Cancelled);
        }
        if !image.confirmed || !facts.preview_confirmed {
            return Err(ImageError::PreviewRequired);
        }
        if !facts.image_consent {
            return Err(ImageError::ImageConsentRequired);
        }
        if &image.profile != profile
            || image.capture_facts.session_generation != facts.session_generation
            || image.capture_facts.permission_revision != facts.permission_revision
            || image.capture_facts.policy_revision != facts.policy_revision
        {
            return Err(ImageError::IdentityChanged);
        }
        if now.saturating_duration_since(image.evidence.captured) > FRESHNESS {
            return Err(ImageError::Expired);
        }
        if image.source.as_ref().is_some_and(|s| !s.verify()) {
            return Err(ImageError::SourceChanged);
        }
        FrozenFeaturePermit::admit(
            ModelFeature::ScreenshotUnderstanding,
            FeatureStage::Dispatch,
            Some(profile),
            facts,
        )
        .map_err(|_| ImageError::CapabilityDenied)?;
        image.evidence.consent_revision = facts.consent_revision;
        image.dispatched = true;
        let attachment = ImageAttachment {
            evidence: image.evidence.clone(),
            pixels: image.pixels.clone(),
            cancel: image.cancel.clone(),
            deadline: image.evidence.captured + LIFETIME,
        };
        image.confirmed = false;
        Ok(attachment)
    }
}
fn session_key(image: &Option<Captured>) -> Result<DictationKey, ImageError> {
    image
        .as_ref()
        .map(|image| image.evidence.session.clone())
        .ok_or(ImageError::Expired)
}
#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ImageCommand {
    Get {
        session: DictationKey,
    },
    PreviewBytes {
        session: DictationKey,
        image_id: String,
    },
    Crop {
        session: DictationKey,
        image_id: String,
        crop: PixelCrop,
    },
    ConfirmPreview {
        session: DictationKey,
        image_id: String,
    },
    Cancel {
        session: DictationKey,
    },
}
pub fn decode_image_command(payload: &str) -> Result<ImageCommand, ImageError> {
    crate::json_payload::decode_bounded(
        payload,
        2048,
        ImageError::IdentityChanged,
        ImageError::IdentityChanged,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_capabilities::*;
    fn key() -> DictationKey {
        DictationKey {
            session_id: uuid::Uuid::new_v4().to_string(),
            generation: 1,
            revision_id: 1,
        }
    }
    fn profile() -> ModelCapabilityProfile {
        let mut p = ModelCapabilityProfile::text_adapter(
            "fixture".into(),
            ModelBinding {
                connection_id: "direct".into(),
                origin: "https://api.example.com".into(),
                model_id: "fixture".into(),
                model_revision: None,
                route_revision: "route1".into(),
                adapter_revision: "image1".into(),
            },
            CapabilityKnowledge::Supported,
            32768,
            2048,
        );
        p.adapter_images = true;
        p.image_limits = Some(ImageCapabilityLimits {
            mime_types: vec!["image/png".into()],
            max_images: 1,
            max_bytes: MAX_BYTES as u32,
            max_edge: 2048,
            max_pixels: 2_000_000,
            max_wire_bytes: 6 * 1024 * 1024,
            estimator_revision: "fixture".into(),
            preprocessing_revision: "fixture".into(),
        });
        let passed = CapabilityEvidence {
            state: EvidenceState::Passed,
            reference: Some("synthetic-fixture-only".into()),
            recorded_at: Some("2026-09-20".into()),
        };
        p.image_probe = passed.clone();
        p.image_quality = passed;
        p
    }
    fn facts() -> AvailabilityFacts {
        AvailabilityFacts {
            session_generation: 1,
            connection: ConnectionState::Connected,
            authentication: AuthenticationMethod::ApiKey,
            quota: QuotaState::Unknown,
            speech_installed: true,
            microphone_allowed: true,
            route_allowed: true,
            policy_revision: 1,
            permission_revision: 1,
            consent_revision: 1,
            accessibility_allowed: true,
            screen_recording_allowed: true,
            source_scope_allowed: true,
            text_consent: true,
            image_consent: true,
            preview_confirmed: true,
            local_preview_requested: true,
            experimental_text_requested: false,
            synthetic_probe_authorized: false,
        }
    }
    fn proof() -> SourceProof {
        SourceProof {
            window_id: 7,
            pid: 42,
            bundle: "fixture.native".into(),
            app_version: "1".into(),
            os_version: "fixture".into(),
            bounds: Rect {
                x: -1000.0,
                y: -100.0,
                width: 200.0,
                height: 100.0,
            },
            display_ids: vec![1, 2],
        }
    }
    fn fixture(
        now: Instant,
    ) -> (
        ImageBroker,
        DictationKey,
        ModelCapabilityProfile,
        AvailabilityFacts,
        String,
    ) {
        let mut broker = ImageBroker::default();
        let session = key();
        let p = profile();
        let f = facts();
        broker
            .install(
                session.clone(),
                &p,
                &f,
                proof(),
                None,
                Zeroizing::new(vec![123; 400 * 200 * 4]),
                400,
                200,
                now,
            )
            .unwrap();
        let id = broker.preview(&session, now).unwrap().image_id;
        (broker, session, p, f, id)
    }
    /// Deterministic noise: a stand-in for a video frame, which PNG cannot compress.
    fn noise(width: u32, height: u32) -> Zeroizing<Vec<u8>> {
        let mut state = 0x9e37_79b9_u32;
        Zeroizing::new(
            (0..width as usize * height as usize * 4)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect(),
        )
    }
    #[test]
    fn a_window_that_fits_is_sent_untouched() {
        let rgba = Zeroizing::new(vec![200u8; 320 * 200 * 4]);
        let (same, width, height, png) = fit(rgba.clone(), 320, 200, MAX_BYTES).unwrap();
        assert_eq!((width, height), (320, 200));
        assert_eq!(*same, *rgba);
        assert!(png.len() < MAX_BYTES);
    }
    #[test]
    fn a_high_entropy_frame_shrinks_until_it_fits_instead_of_failing_the_command() {
        // 1600x1200 noise is about 7.7 MB as PNG: over the 4 MB image limit.
        let rgba = noise(1600, 1200);
        assert!(
            encode(&rgba, 1600, 1200).is_err(),
            "the premise: it is too big"
        );
        let (pixels, width, height, png) = fit(rgba, 1600, 1200, MAX_BYTES).unwrap();
        assert!(png.len() <= MAX_BYTES);
        assert!(width < 1600 && height < 1200);
        assert_eq!(pixels.len(), width as usize * height as usize * 4);
        // The shape of the window is kept to within a pixel of rounding.
        let (ratio, original) = (width as f64 / height as f64, 1600.0 / 1200.0);
        assert!((ratio - original).abs() < 0.01, "{ratio}");
        // What is sent is exactly what the metadata describes.
        let mut decoder = png::Decoder::new(std::io::Cursor::new(&png[..]));
        decoder.set_limits(png::Limits { bytes: 64 << 20 });
        let reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (width, height));
    }
    #[test]
    fn shrinking_averages_the_pixels_it_covers() {
        // Left half black, right half white, 4 wide: a 2 wide result is black then white.
        let mut src = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 2..4 {
                let i = (y * 4 + x) * 4;
                src[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let out = shrink(&src, 4, 2, 2, 1);
        assert_eq!(&out[..], &[0, 0, 0, 0, 255, 255, 255, 255]);
    }
    #[test]
    fn revision_changes_preserve_capture_age_and_never_extend_lifetime() {
        let now = Instant::now();
        let (mut broker, key, profile, facts, id) = fixture(now);
        let next = DictationKey {
            revision_id: key.revision_id + 1,
            ..key.clone()
        };
        broker.rebase(&key, &next).unwrap();
        assert!(broker.preview(&key, now).is_err());
        assert!(broker
            .validate_source(&next, &id, now + Duration::from_secs(31))
            .is_err());
        broker.confirm_preview(&next, &id, now).unwrap();
        let attachment = broker.dispatch(&next, &id, &profile, &facts, now).unwrap();
        assert_eq!(attachment.deadline(), now + LIFETIME);
        assert!(broker.validate_edit(&next, now).is_err());
        let newer = DictationKey {
            revision_id: next.revision_id + 1,
            ..next.clone()
        };
        assert!(broker.rebase(&next, &newer).is_err());
        broker.clear();
        assert!(attachment.is_cancelled());
        assert!(attachment.with_encoded(|b| b.len()).is_err());
    }
    #[test]
    fn rebase_rejects_generation_and_session_swaps() {
        let now = Instant::now();
        let (mut broker, key, _, _, _) = fixture(now);
        let wrong = DictationKey {
            generation: key.generation + 1,
            revision_id: key.revision_id + 1,
            ..key.clone()
        };
        assert!(broker.rebase(&key, &wrong).is_err());
        let wrong = DictationKey {
            session_id: "other".into(),
            revision_id: key.revision_id + 1,
            ..key.clone()
        };
        assert!(broker.rebase(&key, &wrong).is_err());
        assert!(broker.preview(&key, now).is_ok());
    }
    #[test]
    fn negative_origins_and_actual_mixed_dpi_transform() {
        let window = Rect {
            x: -1440.0,
            y: -300.0,
            width: 800.0,
            height: 600.0,
        };
        let crop = Rect {
            x: -1340.0,
            y: -250.0,
            width: 200.0,
            height: 100.0,
        };
        assert_eq!(
            crop.pixels(window, 1200, 900).unwrap(),
            PixelCrop {
                x: 150,
                y: 75,
                width: 300,
                height: 150
            }
        );
        assert!(Rect {
            x: f64::NAN,
            ..crop
        }
        .pixels(window, 1200, 900)
        .is_err());
        assert!(Rect { x: -1500.0, ..crop }
            .pixels(window, 1200, 900)
            .is_err());
    }
    #[test]
    fn unavailable_feature_never_reaches_native_capture() {
        let mut broker = ImageBroker::default();
        let mut p = profile();
        p.adapter_images = false;
        assert_eq!(
            broker
                .capture_native(key(), &p, &facts(), &[], &AtomicBool::new(false))
                .err(),
            Some(ImageError::CapabilityDenied)
        );
        assert!(broker.image.is_none());
    }
    #[test]
    fn crop_creates_new_identity_and_invalidates_previous_confirmation() {
        let now = Instant::now();
        let (mut b, k, p, f, id) = fixture(now);
        b.confirm_preview(&k, &id, now).unwrap();
        let preview = b
            .crop(
                &k,
                &id,
                PixelCrop {
                    x: 20,
                    y: 10,
                    width: 100,
                    height: 50,
                },
                now,
            )
            .unwrap();
        assert_ne!(id, preview.image_id);
        assert!(!preview.preview_confirmed);
        assert_eq!(
            preview.crop_points,
            Rect {
                x: -990.0,
                y: -95.0,
                width: 50.0,
                height: 25.0
            }
        );
        assert!(b.preview_png(&k, &id, now).is_err());
        assert!(b.dispatch(&k, &preview.image_id, &p, &f, now).is_err());
        let bytes = b.preview_png(&k, &preview.image_id, now).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(&*bytes))
            .read_info()
            .unwrap();
        assert_eq!((reader.info().width, reader.info().height), (100, 50));
        assert!(reader.info().uncompressed_latin1_text.is_empty());
    }
    #[test]
    fn text_grant_does_not_authorize_image_or_skip_preview() {
        let now = Instant::now();
        let (mut b, k, p, mut f, id) = fixture(now);
        assert_eq!(
            b.dispatch(&k, &id, &p, &f, now).err(),
            Some(ImageError::PreviewRequired)
        );
        b.confirm_preview(&k, &id, now).unwrap();
        f.image_consent = false;
        assert_eq!(
            b.dispatch(&k, &id, &p, &f, now).err(),
            Some(ImageError::ImageConsentRequired)
        );
    }
    #[test]
    fn source_freshness_and_hard_lifetime_differ() {
        let now = Instant::now();
        let (mut b, k, p, f, id) = fixture(now);
        b.confirm_preview(&k, &id, now).unwrap();
        assert_eq!(
            b.dispatch(&k, &id, &p, &f, now + Duration::from_secs(31))
                .err(),
            Some(ImageError::Expired)
        );
        assert!(b.preview(&k, now + Duration::from_secs(59)).is_ok());
        assert!(b.preview(&k, now + Duration::from_secs(60)).is_err());
        assert!(b.image.is_none());
    }
    #[test]
    fn privacy_clear_zeroes_even_attached_transport_and_dispatch_is_one_use() {
        let now = Instant::now();
        let (mut b, k, p, f, id) = fixture(now);
        b.confirm_preview(&k, &id, now).unwrap();
        let attachment = b.dispatch(&k, &id, &p, &f, now).unwrap();
        assert!(attachment.with_encoded(|bytes| bytes.len()).unwrap() > 0);
        assert!(b.confirm_preview(&k, &id, now).is_err());
        assert!(b.dispatch(&k, &id, &p, &f, now).is_err());
        let shared = attachment.pixels.clone();
        b.clear();
        assert!(attachment
            .with_encoded(|_| panic!("no image after clear"))
            .is_err());
        let pixels = shared.lock().unwrap();
        assert!(pixels.png.is_empty());
        assert!(pixels.rgba.is_empty());
    }
    #[test]
    fn profile_permission_and_session_changes_block_dispatch() {
        let now = Instant::now();
        let (mut b, k, p, f, id) = fixture(now);
        b.confirm_preview(&k, &id, now).unwrap();
        let mut changed = p.clone();
        changed.binding.route_revision = "changed".into();
        assert!(b.dispatch(&k, &id, &changed, &f, now).is_err());
        let mut changed = f.clone();
        changed.permission_revision += 1;
        assert!(b.dispatch(&k, &id, &p, &changed, now).is_err());
        let mut stale = k.clone();
        stale.generation += 1;
        assert!(b.preview_png(&stale, &id, now).is_err());
    }
    #[test]
    fn dimensions_provider_bytes_and_renderer_payload_are_bounded() {
        assert!(encode(&[], 2049, 1).is_err());
        assert!(encode(&[], 2048, 2048).is_err());
        let now = Instant::now();
        let mut b = ImageBroker::default();
        let mut p = profile();
        p.image_limits.as_mut().unwrap().max_bytes = 8;
        assert_eq!(
            b.install(
                key(),
                &p,
                &facts(),
                proof(),
                None,
                Zeroizing::new(vec![0; 16]),
                2,
                2,
                now
            )
            .err(),
            Some(ImageError::ImageTooLarge)
        );
        for payload in [
            r#"{"kind":"capture","path":"/tmp/private.png"}"#,
            r#"{"kind":"capture","url":"https://example.com/image"}"#,
            r#"{"kind":"capture","base64":"secret"}"#,
        ] {
            assert!(decode_image_command(payload).is_err());
        }
    }
    #[test]
    fn source_admission_is_exact_version_and_os() {
        let approved =
            SourceAdmission::reviewed("fixture.native".into(), "1".into(), "fixture".into())
                .unwrap();
        let mut source = proof();
        assert!(approved.admits(&source));
        source.app_version = "2".into();
        assert!(!approved.admits(&source));
    }
    /// Functional default: an ordinary app's window may be captured when the user asks;
    /// a password manager or the lock screen never, whichever record is consulted.
    #[test]
    fn ordinary_apps_are_admitted_and_secure_contexts_never_are() {
        let open = SourceAdmission::ordinary_apps();
        let mut source = proof();
        assert!(open.admits(&source));
        source.app_version = "any".into();
        source.bundle = "com.apple.Safari".into();
        assert!(open.admits(&source));
        for denied in [
            "com.1password.1password",
            "com.bitwarden.desktop",
            "com.apple.keychainaccess",
            "com.apple.Passwords",
            "com.apple.loginwindow",
        ] {
            source.bundle = denied.into();
            assert!(!open.admits(&source), "{denied}");
            let exact =
                SourceAdmission::reviewed(denied.into(), "any".into(), source.os_version.clone())
                    .unwrap();
            assert!(!exact.admits(&source), "{denied}");
        }
    }
    #[test]
    fn incompressible_png_cannot_exceed_encoded_byte_limit() {
        let mut state = 0x12345678u32;
        let mut bytes = Zeroizing::new(vec![0; 2048 * 976 * 4]);
        for value in bytes.iter_mut() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *value = state as u8;
        }
        assert_eq!(
            encode(&bytes, 2048, 976).err(),
            Some(ImageError::ImageTooLarge)
        );
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn native_sensitive_policy_fails_closed_on_lookup_or_permission_loss() {
        extern "C" {
            fn jargon_image_sensitive_eligible(
                ax: bool,
                focused: bool,
                known: bool,
                secure: bool,
            ) -> bool;
        }
        for (ax, focused, known, secure) in [
            (false, true, true, false),
            (true, false, true, false),
            (true, true, false, false),
            (true, true, true, true),
        ] {
            // SAFETY: a pure native predicate over four booleans.
            assert!(!unsafe { jargon_image_sensitive_eligible(ax, focused, known, secure) });
        }
        // SAFETY: a pure native predicate over four booleans.
        assert!(unsafe { jargon_image_sensitive_eligible(true, true, true, false) });
    }
}
