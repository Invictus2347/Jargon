//! Bounded native one-window capture. No file or renderer payload input.
use super::image_context::{ImageError, Rect, SourceProof};
use std::sync::atomic::{AtomicBool, Ordering};
use zeroize::Zeroizing;
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeSource {
    window_id: u32,
    pid: i32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    bundle: [u8; 256],
    version: [u8; 128],
    os: [u8; 128],
    displays: [u32; 16],
    display_count: u32,
}
#[cfg(target_os = "macos")]
#[repr(C)]
struct NativePixels {
    bytes: *mut u8,
    len: usize,
    width: u32,
    height: u32,
    reason: i32,
}
#[derive(Clone)]
pub struct BoundSource {
    pub(crate) proof: SourceProof,
    #[cfg(target_os = "macos")]
    native: NativeSource,
}
impl BoundSource {
    pub fn proof(&self) -> &SourceProof {
        &self.proof
    }
    pub fn bind() -> Result<Self, ImageError> {
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn jargon_image_bind(out: *mut NativeSource) -> bool;
            }
            // SAFETY: `NativeSource` is plain `repr(C)` numbers and byte arrays, valid when zeroed.
            let mut native: NativeSource = unsafe { std::mem::zeroed() };
            // SAFETY: `native` is a live, writable `JargonImageSource` the native side fills in.
            if !unsafe { jargon_image_bind(&mut native) } {
                return Err(ImageError::SourceDenied);
            }
            let string = |bytes: &[u8]| {
                String::from_utf8(
                    bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())].to_vec(),
                )
                .map_err(|_| ImageError::SourceDenied)
            };
            if native.display_count == 0 || native.display_count > 16 {
                return Err(ImageError::SourceDenied);
            }
            let proof = SourceProof {
                window_id: native.window_id,
                pid: native.pid,
                bundle: string(&native.bundle)?,
                app_version: string(&native.version)?,
                os_version: string(&native.os)?,
                bounds: Rect {
                    x: native.x,
                    y: native.y,
                    width: native.width,
                    height: native.height,
                },
                display_ids: native.displays[..native.display_count as usize].to_vec(),
            };
            proof.bounds.validate()?;
            Ok(Self { proof, native })
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err(ImageError::Unavailable)
        }
    }
    pub fn verify(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn jargon_image_verify(source: *const NativeSource) -> bool;
            }
            // SAFETY: `self.native` is the `repr(C)` source `bind` filled; it is only read.
            unsafe { jargon_image_verify(&self.native) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
    pub(crate) fn capture(
        &self,
        timeout_ms: u32,
        cancel: &AtomicBool,
    ) -> Result<(Zeroizing<Vec<u8>>, u32, u32), ImageError> {
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn jargon_image_capture(
                    source: *const NativeSource,
                    timeout_ms: u32,
                    current: extern "C" fn(*mut std::ffi::c_void) -> bool,
                    context: *mut std::ffi::c_void,
                    out: *mut NativePixels,
                );
                fn jargon_image_free(bytes: *mut u8, len: usize);
            }
            let mut out = NativePixels {
                bytes: std::ptr::null_mut(),
                len: 0,
                width: 0,
                height: 0,
                reason: 1,
            };
            extern "C" fn current(context: *mut std::ffi::c_void) -> bool {
                if context.is_null() {
                    return false;
                }
                // SAFETY: the context is the caller's `cancel` flag, which outlives the capture
                // call; the native side stops calling back once it returns.
                !unsafe { &*(context as *const AtomicBool) }.load(Ordering::Acquire)
            }
            // SAFETY: every pointer is live for the call. The native side checks the source,
            // calls `current` only until it returns, and fills `out` with a buffer we free below.
            unsafe {
                jargon_image_capture(
                    &self.native,
                    timeout_ms,
                    current,
                    (cancel as *const AtomicBool).cast_mut().cast(),
                    &mut out,
                )
            };
            let valid = out.reason == 0
                && !out.bytes.is_null()
                && out.width > 0
                && out.height > 0
                && out.width <= 2048
                && out.height <= 2048
                && u64::from(out.width) * u64::from(out.height) <= 2_000_000
                && out.len == out.width as usize * out.height as usize * 4;
            let result = if valid {
                Ok((
                    Zeroizing::new(
                        // SAFETY: `valid` checked a non-null native buffer of exactly `out.len`
                        // bytes, freed only after this copy.
                        unsafe { std::slice::from_raw_parts(out.bytes, out.len) }.to_vec(),
                    ),
                    out.width,
                    out.height,
                ))
            } else {
                Err(ImageError::CaptureFailed)
            };
            if !out.bytes.is_null() {
                // SAFETY: the buffer and length came from `jargon_image_capture` and are freed once.
                unsafe { jargon_image_free(out.bytes, out.len) }
            }
            result
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err(ImageError::Unavailable)
        }
    }
}
