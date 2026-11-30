use crate::{CancellationToken, Result, SpeechError};

/// Most distinct fractional phases a precomputed kernel table may hold (16 kHz / gcd(rate, 16 kHz)).
/// 44.1 kHz needs 160 and 48 kHz needs 1; an odd rate beyond this keeps the direct evaluation.
const MAX_PHASES: usize = 2048;

/// Resample mono PCM with a Hann-windowed sinc low-pass filter. Native capture
/// retains its own rate; only this adapter converts into the recognizer's 16 kHz.
/// Bounds include the native session's 120 second maximum; no audio is written.
///
/// The filter weights depend only on the fractional position of each output sample, and
/// for any integer rate that fraction repeats every `16000 / gcd(rate, 16000)` outputs. The
/// weights are therefore computed once per phase instead of once per tap per output sample
/// (two `sin`/`cos` per tap would otherwise dominate the time between key-up and recognition).
/// Results match the direct evaluation to floating-point rounding.
pub fn resample_to_16khz(input: &[f32], rate: u32, cancel: &CancellationToken) -> Result<Vec<f32>> {
    cancel.check()?;
    if !(8_000..=192_000).contains(&rate)
        || input.is_empty()
        || input.len() > rate as usize * 120
        || input.iter().any(|x| !x.is_finite() || x.abs() > 1.01)
    {
        return Err(SpeechError::InvalidAudio);
    }
    if rate == 16_000 {
        return Ok(input.to_vec());
    }
    let ratio = 16_000.0 / rate as f64;
    let count = (input.len() as f64 * ratio).round() as usize;
    let cutoff = ratio.min(1.0) * 0.95;
    // Scale support for high native rates so the anti-alias filter retains
    // approximately 32 input-independent taps per output sample interval.
    let radius = (32.0 / ratio.min(1.0)).ceil() as isize;
    let phases = (16_000 / gcd(rate, 16_000)) as usize;
    if phases > MAX_PHASES {
        return resample_direct(input, count, ratio, cutoff, radius, cancel);
    }
    let taps = 2 * radius as usize;
    // kernel[phase * taps + j] weights input[center - radius + 1 + j].
    let mut kernel = vec![0.0f64; phases * taps];
    let mut totals = vec![0.0f64; phases];
    for phase in 0..phases {
        let fraction = (phase as u64 * u64::from(rate) % 16_000) as f64 / 16_000.0;
        let row = &mut kernel[phase * taps..(phase + 1) * taps];
        for (j, slot) in row.iter_mut().enumerate() {
            // distance = position - k, with k = center - radius + 1 + j.
            let distance = fraction + (radius - 1 - j as isize) as f64;
            *slot = tap_weight(distance, cutoff, radius);
        }
        totals[phase] = row.iter().sum();
    }
    let len = input.len() as isize;
    let mut output = Vec::with_capacity(count);
    for i in 0..count {
        if i % 1024 == 0 {
            cancel.check()?;
        }
        let numerator = i as u64 * u64::from(rate);
        let center = (numerator / 16_000) as isize;
        let phase = i % phases;
        let first = center - radius + 1;
        let row = &kernel[phase * taps..(phase + 1) * taps];
        let (sum, weight) = if first >= 0 && center + radius < len {
            let window = &input[first as usize..first as usize + taps];
            let sum: f64 = window
                .iter()
                .zip(row)
                .map(|(sample, w)| f64::from(*sample) * w)
                .sum();
            (sum, totals[phase])
        } else {
            // The filter hangs off an edge of the take: normalise over the taps that exist.
            let mut sum = 0.0;
            let mut weight = 0.0;
            for (j, w) in row.iter().enumerate() {
                let k = first + j as isize;
                if k < 0 || k >= len {
                    continue;
                }
                sum += f64::from(input[k as usize]) * w;
                weight += w;
            }
            (sum, weight)
        };
        output.push((sum / weight) as f32);
    }
    cancel.check()?;
    Ok(output)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
/// Windowed-sinc weight of a tap `distance` input samples from the output position.
fn tap_weight(distance: f64, cutoff: f64, radius: isize) -> f64 {
    let x = std::f64::consts::PI * distance * cutoff;
    let sinc = if x.abs() < 1e-12 { 1.0 } else { x.sin() / x };
    let window = 0.5 + 0.5 * (std::f64::consts::PI * distance / radius as f64).cos();
    cutoff * sinc * window
}
/// The original per-sample evaluation: used for rates whose phase table would be large, and
/// as the reference the table implementation is tested against.
fn resample_direct(
    input: &[f32],
    count: usize,
    ratio: f64,
    cutoff: f64,
    radius: isize,
    cancel: &CancellationToken,
) -> Result<Vec<f32>> {
    let mut output = Vec::with_capacity(count);
    for i in 0..count {
        if i % 1024 == 0 {
            cancel.check()?;
        }
        let position = i as f64 / ratio;
        let center = position.floor() as isize;
        let mut sum = 0.0;
        let mut weight = 0.0;
        for k in center - radius + 1..=center + radius {
            if k < 0 || k >= input.len() as isize {
                continue;
            }
            let w = tap_weight(position - k as f64, cutoff, radius);
            sum += input[k as usize] as f64 * w;
            weight += w;
        }
        output.push((sum / weight) as f32);
    }
    cancel.check()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_rate_length_dc_and_passthrough() {
        let c = CancellationToken::new();
        for rate in [8_000, 44_100, 48_000, 96_000] {
            let out = resample_to_16khz(&vec![0.25; rate as usize / 10], rate, &c).unwrap();
            assert_eq!(out.len(), 1_600);
            assert!(out.iter().all(|x| (x - 0.25).abs() < 0.0001));
        }
        assert_eq!(
            resample_to_16khz(&[0.2, -0.1], 16_000, &c).unwrap(),
            [0.2, -0.1]
        );
    }
    #[test]
    fn suppresses_above_nyquist_instead_of_aliasing() {
        let tone = |hz: f64| {
            (0..4800)
                .map(|i| (2.0 * std::f64::consts::PI * hz * i as f64 / 48000.0).sin() as f32)
                .collect::<Vec<_>>()
        };
        let rms = |s: Vec<f32>| {
            (s[100..s.len() - 100].iter().map(|x| x * x).sum::<f32>() / (s.len() - 200) as f32)
                .sqrt()
        };
        let c = CancellationToken::new();
        assert!(rms(resample_to_16khz(&tone(1000.0), 48000, &c).unwrap()) > 0.69);
        assert!(rms(resample_to_16khz(&tone(12000.0), 48000, &c).unwrap()) < 0.001);
    }
    /// The phase table must be the same filter as the direct evaluation, edges included.
    #[test]
    fn phase_table_matches_the_direct_evaluation() {
        let c = CancellationToken::new();
        for rate in [8_000u32, 22_050, 32_000, 44_100, 48_000, 96_000] {
            let n = rate as usize / 5 + 37;
            let input: Vec<f32> = (0..n)
                .map(|i| {
                    let t = i as f64 / rate as f64;
                    (0.4 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()
                        + 0.3 * (2.0 * std::f64::consts::PI * 3100.0 * t).sin()
                        + 0.1 * ((i * 7919 % 101) as f64 / 101.0 - 0.5)) as f32
                })
                .collect();
            let fast = resample_to_16khz(&input, rate, &c).unwrap();
            let ratio = 16_000.0 / rate as f64;
            let count = (input.len() as f64 * ratio).round() as usize;
            let cutoff = ratio.min(1.0) * 0.95;
            let radius = (32.0 / ratio.min(1.0)).ceil() as isize;
            let direct = resample_direct(&input, count, ratio, cutoff, radius, &c).unwrap();
            assert_eq!(fast.len(), direct.len(), "{rate}");
            let worst = fast
                .iter()
                .zip(&direct)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-5, "{rate} Hz: worst difference {worst}");
        }
    }
    #[test]
    fn an_odd_rate_with_many_phases_still_resamples() {
        let c = CancellationToken::new();
        let out = resample_to_16khz(&vec![0.25; 4799], 47_999, &c).unwrap();
        assert!((out.len() as i64 - 1_600).abs() <= 1);
        assert!(out.iter().all(|x| (x - 0.25).abs() < 0.0001));
    }
    #[test]
    fn rejects_invalid_and_cancelled_audio() {
        let c = CancellationToken::new();
        assert!(matches!(
            resample_to_16khz(&[f32::NAN], 16000, &c),
            Err(SpeechError::InvalidAudio)
        ));
        assert!(resample_to_16khz(&[], 16000, &c).is_err());
        c.cancel();
        assert!(matches!(
            resample_to_16khz(&[0.0], 48000, &c),
            Err(SpeechError::Cancelled)
        ));
    }
}
