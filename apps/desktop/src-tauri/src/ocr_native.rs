//! Local Apple Vision only. Pixels never leave process memory or reach a provider adapter.
use crate::ocr_context::{OcrError, OcrRegion};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "macos")]
use zeroize::Zeroize;
#[repr(C)]
#[derive(Clone, Copy)]
struct NativeRegion {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    confidence: f32,
    length: u32,
    text: [u8; 1024],
}
#[repr(C)]
struct NativeOutput {
    count: u32,
    reason: i32,
    truncated: bool,
    regions: [NativeRegion; 64],
}
/// Top-to-bottom lines, left-to-right within a line, with ids renumbered to match.
/// Vision promises no observation order, and a reply read from the screen depends on which
/// message comes last.
pub(crate) fn reading_order(regions: &mut [OcrRegion]) {
    let center = |r: &OcrRegion| r.y + r.height / 2.0;
    regions.sort_by(|a, b| center(a).total_cmp(&center(b)));
    let mut start = 0;
    while start < regions.len() {
        let anchor = center(&regions[start]);
        let band = regions[start].height * 0.6;
        let mut end = start + 1;
        while end < regions.len() && (center(&regions[end]) - anchor).abs() <= band {
            end += 1;
        }
        regions[start..end].sort_by(|a, b| a.x.total_cmp(&b.x));
        start = end;
    }
    for (index, region) in regions.iter_mut().enumerate() {
        region.id = index as u32;
    }
}
pub fn recognize(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    timeout_ms: u32,
    cancel: &AtomicBool,
) -> Result<(Vec<OcrRegion>, bool), OcrError> {
    if cancel.load(Ordering::Acquire) {
        return Err(OcrError::Cancelled);
    }
    if timeout_ms == 0 {
        return Err(OcrError::Deadline);
    }
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn jargon_ocr_recognize(
                rgba: *mut u8,
                len: usize,
                width: u32,
                height: u32,
                timeout_ms: u32,
                current: extern "C" fn(*mut std::ffi::c_void) -> bool,
                context: *mut std::ffi::c_void,
                out: *mut NativeOutput,
            );
        }
        extern "C" fn current(context: *mut std::ffi::c_void) -> bool {
            !context.is_null()
                // SAFETY: the context is the caller's cancel flag, alive for the whole
                // recognition call; the native side calls back only during it.
                && !unsafe { &*(context as *const AtomicBool) }.load(Ordering::Acquire)
        }
        let mut out = Box::new(NativeOutput {
            count: 0,
            reason: 1,
            truncated: false,
            regions: [NativeRegion {
                x: 0.,
                y: 0.,
                width: 0.,
                height: 0.,
                confidence: 0.,
                length: 0,
                text: [0; 1024],
            }; 64],
        });
        // SAFETY: `rgba` and the boxed `out` are live and exclusively borrowed for the call;
        // the native side validates length against width and height before reading.
        // `ocr.m` wraps `rgba` in a data provider without copying it, so the bytes must outlive
        // every Core Graphics and Vision object built on them. It releases the provider, the
        // image, the request and the handler, and drains its autorelease pool, before
        // returning, so no native reference to `rgba` survives the call.
        unsafe {
            jargon_ocr_recognize(
                rgba.as_mut_ptr(),
                rgba.len(),
                width,
                height,
                timeout_ms,
                current,
                (cancel as *const AtomicBool).cast_mut().cast(),
                out.as_mut(),
            )
        };
        let result = (|| {
            if cancel.load(Ordering::Acquire) {
                return Err(OcrError::Cancelled);
            }
            match out.reason {
                2 => return Err(OcrError::Deadline),
                3 => return Err(OcrError::Cancelled),
                4 => return Err(OcrError::NoText),
                0 => {}
                _ => return Err(OcrError::RecognitionFailed),
            }
            if out.count > 64 {
                return Err(OcrError::InvalidOutput);
            }
            let mut regions = Vec::new();
            for (index, r) in out.regions[..out.count as usize].iter().enumerate() {
                if r.length as usize >= r.text.len() {
                    return Err(OcrError::InvalidOutput);
                }
                let text = std::str::from_utf8(&r.text[..r.length as usize])
                    .map_err(|_| OcrError::InvalidOutput)?
                    .to_owned();
                regions.push(OcrRegion {
                    id: index as u32,
                    text,
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                    confidence: r.confidence,
                });
            }
            reading_order(&mut regions);
            Ok((regions, out.truncated))
        })();
        for region in &mut out.regions {
            region.text.zeroize();
        }
        result
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (rgba, width, height);
        Err(OcrError::Unavailable)
    }
}
#[cfg(test)]
mod order_tests {
    use super::*;
    fn region(id: u32, text: &str, x: f32, y: f32) -> OcrRegion {
        OcrRegion {
            id,
            text: text.into(),
            x,
            y,
            width: 0.2,
            height: 0.04,
            confidence: 0.9,
        }
    }
    #[test]
    fn regions_read_in_lines_top_to_bottom_then_left_to_right() {
        let mut regions = vec![
            region(0, "latest reply", 0.1, 0.80),
            region(1, "Alex", 0.1, 0.10),
            region(2, "9:14 AM", 0.7, 0.105),
            region(3, "Can you confirm Thursday?", 0.1, 0.30),
        ];
        reading_order(&mut regions);
        let text: Vec<&str> = regions.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            text,
            [
                "Alex",
                "9:14 AM",
                "Can you confirm Thursday?",
                "latest reply"
            ]
        );
        assert!(regions.iter().enumerate().all(|(i, r)| r.id == i as u32));
    }
}
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn cancelled_or_zero_deadline_never_runs_recognition() {
        let mut pixels = vec![255; 16];
        assert!(matches!(
            recognize(&mut pixels, 2, 2, 1500, &AtomicBool::new(true)),
            Err(OcrError::Cancelled)
        ));
        assert!(matches!(
            recognize(&mut pixels, 2, 2, 0, &AtomicBool::new(false)),
            Err(OcrError::Deadline)
        ));
    }
}
