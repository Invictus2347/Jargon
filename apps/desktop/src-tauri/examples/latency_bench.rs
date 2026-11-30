//! Latency bench for the parts of the pipeline that do not need a network, a microphone,
//! a screen or a provider key. It runs the real code on a recording you supply, a 16 kHz mono
//! 16-bit PCM WAV of speech:
//!
//!   cargo run --release --example latency_bench -- \
//!       --wav SPEECH.wav [--model-root DIR] [--iters 5] [--net]
//!
//! `--model-root` must be a COPY of a speech root that already holds a verified model and a
//! `selection.json` (the service takes an exclusive lock on its root, so never point it at the
//! installed app's directory). Without it the speech section is skipped.
//!
//! Sections: resample, asr (cold load, first and warm transcribes at a native 48 kHz take),
//! screenshot (synthetic window encode, validate, base64), compile (request build) and, only with
//! `--net`, an unauthenticated HEAD to the OpenAI origin timed cold (fresh client) and warm
//! (pooled connection) to show what a key-down connection warm-up buys. No content leaves the
//! machine: the HEAD carries no body, no credentials and no user data.
//! Output: one JSON document on stdout, a markdown table on stderr.
use jargon_domain::image_context::encode_for_bench;
use jargon_speech::{CancellationToken, SpeechService};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if jargon_speech::is_worker_invocation() {
        return jargon_speech::run_worker().map_err(Into::into);
    }
    let mut model_root: Option<PathBuf> = None;
    let mut wav: Option<PathBuf> = None;
    let mut iters = 5usize;
    let mut net = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model-root" => model_root = args.next().map(PathBuf::from),
            "--wav" => wav = args.next().map(PathBuf::from),
            "--iters" => iters = args.next().and_then(|v| v.parse().ok()).unwrap_or(5),
            "--net" => net = true,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    let mut report = Report::default();
    let wav = wav.ok_or("--wav SPEECH.wav is required: a 16 kHz mono 16-bit PCM recording")?;
    let samples16 = read_wav(&wav)?;
    let seconds = samples16.len() as f64 / 16_000.0;
    report.put(
        "fixture_seconds",
        serde_json::json!(seconds),
        format!("{seconds:.2} s of 16 kHz speech"),
    );
    // The microphone delivers its native rate (48 kHz on built-in Macs, 44.1 kHz on many USB devices).
    let samples48 = linear_resample(&samples16, 16_000, 48_000);
    let samples44 = linear_resample(&samples16, 16_000, 44_100);

    // ---- resample ----
    let cancel = CancellationToken::new();
    for (label, rate, samples) in [
        ("48k", 48_000u32, &samples48),
        ("44.1k", 44_100, &samples44),
    ] {
        let timings = repeat(iters, || {
            jargon_speech::resample_to_16khz(samples, rate, &cancel).map(|v| v.len())
        })?;
        let (min, med) = (min_ms(&timings), median_ms(&timings));
        report.put(
            &format!("resample_{label}_ms"),
            serde_json::json!({"min": min, "median": med}),
            format!("resample {label} -> 16k: median {med:.1} ms (min {min:.1})"),
        );
    }

    if let Some(root) = model_root {
        bench_asr(&mut report, &root, &samples48, iters, &cancel)?;
    }
    bench_screenshots(&mut report, iters)?;
    bench_compile(&mut report, iters)?;
    if net {
        bench_network(&mut report, iters)?;
    }
    report.print()
}

/// The JSON report and the rows of the markdown table, filled side by side.
#[derive(Default)]
struct Report {
    values: serde_json::Map<String, serde_json::Value>,
    rows: Vec<(String, String)>,
}
impl Report {
    fn put(&mut self, name: &str, value: serde_json::Value, shown: String) {
        self.values.insert(name.into(), value);
        self.rows.push((name.into(), shown));
    }
    fn print(self) -> Result<(), Box<dyn std::error::Error>> {
        println!("{}", serde_json::to_string_pretty(&self.values)?);
        eprintln!("\n| measure | value |\n|---|---|");
        for (name, shown) in self.rows {
            eprintln!("| {name} | {shown} |");
        }
        Ok(())
    }
}

/// Cold load, first and warm transcribes of a native 48 kHz take.
fn bench_asr(
    report: &mut Report,
    root: &std::path::Path,
    samples48: &[f32],
    iters: usize,
    cancel: &CancellationToken,
) -> Result<(), Box<dyn std::error::Error>> {
    let service = SpeechService::new(root)?;
    let status = service.status()?;
    let model = status
        .selected_model_id
        .clone()
        .ok_or("model root has no selection.json")?;
    let begin = Instant::now();
    service.load()?;
    let load_ms = ms(begin.elapsed());
    report.put(
        "asr_cold_load_ms",
        serde_json::json!(load_ms),
        format!("asr cold load ({model}): {load_ms:.0} ms"),
    );
    let hints = jargon_speech::FrozenRecognitionHints::new(&model, &[])?;
    let mut transcripts = Vec::new();
    let mut text = String::new();
    for _ in 0..(iters + 1) {
        let begin = Instant::now();
        text = service.transcribe_with_hints(samples48, 48_000, cancel, &hints)?;
        transcripts.push(begin.elapsed());
    }
    let first = ms(transcripts[0]);
    let warm = &transcripts[1..];
    report.put(
        "asr_first_transcribe_ms",
        serde_json::json!(first),
        format!("asr first transcribe after load (48 kHz take): {first:.0} ms"),
    );
    report.put(
        "asr_warm_transcribe_ms",
        serde_json::json!({"min": min_ms(warm), "median": median_ms(warm)}),
        format!(
            "asr warm transcribe (48 kHz take): median {:.0} ms (min {:.0})",
            median_ms(warm),
            min_ms(warm)
        ),
    );
    report.put(
        "asr_transcript_words",
        serde_json::json!(text.split_whitespace().count()),
        format!(
            "transcript length: {} words",
            text.split_whitespace().count()
        ),
    );
    service.unload()?;
    Ok(())
}

/// Screenshot encode on a synthetic window; sizes follow the capture caps.
fn bench_screenshots(report: &mut Report, iters: usize) -> Result<(), Box<dyn std::error::Error>> {
    for (label, w, h) in [("2mp_cap", 1920u32, 1040u32), ("1.15mp_cap", 1568, 733)] {
        let rgba = synthetic_window(w, h);
        let timings = repeat(iters, || {
            encode_for_bench(rgba.clone(), w, h, 4 * 1024 * 1024).map(|(_, _, png)| png.len())
        })?;
        let (_, _, png) = encode_for_bench(rgba.clone(), w, h, 4 * 1024 * 1024)
            .map_err(|e| format!("encode {e:?}"))?;
        let med = median_ms(&timings);
        let kb = png.len() as f64 / 1024.0;
        let meta = jargon_compose::ImageEvidenceV2 {
            image_id: uuid_like(),
            mime: "image/png".into(),
            width: w,
            height: h,
            byte_count: png.len() as u32,
            preprocessing_revision: jargon_direct_api::IMAGE_PREPROCESSING_REVISION.into(),
            capability_profile_id: "bench".into(),
            capability_profile_revision: 1,
            consent_revision: 1,
        };
        let validate = repeat(iters, || jargon_direct_api::validate_png(&meta, &png))?;
        let b64 = repeat(iters, || {
            use base64::Engine;
            Ok::<_, std::convert::Infallible>(
                base64::engine::general_purpose::STANDARD.encode(&png).len(),
            )
        })?;
        report.put(
            &format!("screenshot_{label}"),
            serde_json::json!({
                "width": w, "height": h, "png_kib": kb,
                "encode_ms": med, "validate_png_ms": median_ms(&validate), "base64_ms": median_ms(&b64)
            }),
            format!(
                "screenshot {label} ({w}x{h}): encode {med:.0} ms, {kb:.0} KiB PNG, validate {:.0} ms, base64 {:.1} ms",
                median_ms(&validate),
                median_ms(&b64)
            ),
        );
    }
    Ok(())
}

/// Request build (compile).
fn bench_compile(report: &mut Report, iters: usize) -> Result<(), Box<dyn std::error::Error>> {
    for (label, text_bytes) in [("short_dictation", 0usize), ("two_kib_dictation", 2048)] {
        let timings = repeat(iters * 20, || compile_once(text_bytes))?;
        report.put(
            &format!("compile_{label}_ms"),
            serde_json::json!({"median": median_ms(&timings)}),
            format!(
                "request compile ({label}): median {:.2} ms",
                median_ms(&timings)
            ),
        );
    }
    Ok(())
}

/// Network warm-up value: provider HEAD, cold and pooled.
fn bench_network(report: &mut Report, iters: usize) -> Result<(), Box<dyn std::error::Error>> {
    let (cold, warm) = tauri::async_runtime::block_on(net_cold_warm(iters.max(3)))?;
    report.put(
        "net_head_cold_ms",
        serde_json::json!({"median": median_ms(&cold), "min": min_ms(&cold)}),
        format!(
            "provider HEAD, fresh client (DNS+TCP+TLS+req): median {:.0} ms",
            median_ms(&cold)
        ),
    );
    report.put(
        "net_head_warm_ms",
        serde_json::json!({"median": median_ms(&warm), "min": min_ms(&warm)}),
        format!(
            "provider HEAD, pooled keep-alive connection: median {:.0} ms",
            median_ms(&warm)
        ),
    );
    Ok(())
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
fn sorted(values: &[Duration]) -> Vec<f64> {
    let mut v: Vec<f64> = values.iter().map(|d| ms(*d)).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    v
}
fn median_ms(values: &[Duration]) -> f64 {
    let v = sorted(values);
    v[v.len() / 2]
}
fn min_ms(values: &[Duration]) -> f64 {
    sorted(values)[0]
}
/// Runs `work` once to warm caches (not recorded), then `iters` timed times.
fn repeat<T, E: std::fmt::Debug>(
    iters: usize,
    mut work: impl FnMut() -> Result<T, E>,
) -> Result<Vec<Duration>, Box<dyn std::error::Error>> {
    work().map_err(|e| format!("{e:?}"))?;
    let mut out = Vec::new();
    for _ in 0..iters {
        let begin = Instant::now();
        let value = work().map_err(|e| format!("{e:?}"))?;
        std::hint::black_box(value);
        out.push(begin.elapsed());
    }
    Ok(out)
}
fn read_wav(path: &PathBuf) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let mut cursor = 12;
    let (mut channels, mut rate, mut bits) = (0u16, 0u32, 0u16);
    while cursor + 8 <= bytes.len() {
        let id = &bytes[cursor..cursor + 4];
        let size = u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into()?) as usize;
        let body = cursor + 8;
        if id == b"fmt " {
            channels = u16::from_le_bytes(bytes[body + 2..body + 4].try_into()?);
            rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into()?);
            bits = u16::from_le_bytes(bytes[body + 14..body + 16].try_into()?);
        } else if id == b"data" {
            if channels != 1 || rate != 16_000 || bits != 16 {
                return Err("fixture must be 16-bit mono 16 kHz".into());
            }
            return Ok(bytes[body..(body + size).min(bytes.len())]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect());
        }
        cursor = body + size + (size & 1);
    }
    Err("no data chunk".into())
}
fn linear_resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let count = (input.len() as u64 * u64::from(to) / u64::from(from)) as usize;
    (0..count)
        .map(|i| {
            let position = i as f64 * f64::from(from) / f64::from(to);
            let index = position.floor() as usize;
            let fraction = (position - index as f64) as f32;
            let a = input[index.min(input.len() - 1)];
            let b = input[(index + 1).min(input.len() - 1)];
            a + (b - a) * fraction
        })
        .collect()
}
fn uuid_like() -> String {
    "00000000-0000-4000-8000-000000000001".into()
}
/// A deterministic stand-in for a window: flat panels, text-like glyph rows, a gradient and a
/// photo-like noisy region, so PNG compression behaves like a real UI screenshot.
fn synthetic_window(width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut px = vec![255u8; w * h * 4];
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let set = |px: &mut Vec<u8>, x: usize, y: usize, rgb: [u8; 3]| {
        let i = (y * w + x) * 4;
        px[i] = rgb[0];
        px[i + 1] = rgb[1];
        px[i + 2] = rgb[2];
        px[i + 3] = 255;
    };
    for y in 0..h {
        for x in 0..w {
            let rgb = if y < 60 {
                [236, 236, 240]
            } else if x < 220 {
                [246, 246, 248]
            } else {
                [255, 255, 255]
            };
            set(&mut px, x, y, rgb);
        }
    }
    // Text rows: 7x11 glyph cells with random strokes.
    for row in 0..((h - 80) / 18) {
        let y0 = 70 + row * 18;
        let mut x0 = 240;
        while x0 + 8 < w - 40 {
            if next() % 7 == 0 {
                x0 += 8;
                continue;
            }
            let glyph = next();
            for gy in 0..11 {
                for gx in 0..6 {
                    if (glyph >> ((gy * 6 + gx) % 60)) & 1 == 1 {
                        set(&mut px, x0 + gx, y0 + gy, [30, 30, 36]);
                    }
                }
            }
            x0 += 8;
        }
    }
    // Sidebar items.
    for item in 0..((h - 80) / 28) {
        let y0 = 74 + item * 28;
        for y in y0..(y0 + 10).min(h) {
            for x in 24..(24 + 60 + (next() % 100) as usize).min(210) {
                set(&mut px, x, y, [90, 96, 110]);
            }
        }
    }
    // Gradient banner and a photo-like noisy block (hard to compress).
    for y in 10..50.min(h) {
        for x in 20..(w / 2) {
            let t = x as f32 / (w as f32 / 2.0);
            set(
                &mut px,
                x,
                y,
                [(40.0 + 180.0 * t) as u8, 90, (220.0 - 120.0 * t) as u8],
            );
        }
    }
    let (px0, py0) = (w - 380, 80);
    for y in py0..(py0 + 220).min(h) {
        for x in px0..(px0 + 340).min(w) {
            let n = (next() & 0x3f) as u8;
            set(&mut px, x, y, [100 + n, 120 + n / 2, 90 + n]);
        }
    }
    px
}
fn compile_once(text_bytes: usize) -> Result<usize, String> {
    use jargon_compose::*;
    let source = RuleRef {
        source: RuleSource::Neutral,
        id: "bench-default".into(),
        revision: 1,
    };
    let mut text =
        "Draft a reply that confirms Thursday at nine and asks which room we have.".to_string();
    while text.len() < text_bytes {
        text.push_str(" Please also keep the agenda short.");
    }
    let identity = Identity {
        schema_version: 1,
        session_id: "latency-bench".into(),
        revision_id: 1,
        generation: 1,
        attempt_id: "00000000-0000-4000-8000-000000000002".into(),
    };
    let policy = PolicyStamp {
        built_in_policy_version: POLICY_VERSION.into(),
        perspective_policy_version: PERSPECTIVE_POLICY_VERSION.into(),
        workspace_policy_digest: "personal".into(),
        consent_revision: 1,
    };
    let request = ComposeRequestV1 {
        identity: identity.clone(),
        policy: policy.clone(),
        request: Request {
            reply_task: None,
            original_revision_id: 1,
            baseline_revision_id: 1,
            text,
            clarification: None,
            intent: Intent::FluentWriting,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
        },
        controls: Controls {
            mode: Mode::Jargonize,
            literal: false,
            mappings_enabled: true,
            level: Level::Low,
            perspective: Perspective::Auto,
            capability_mode: CapabilityMode::Off,
            context_scope: ContextScope::Off,
            custom_role: None,
        },
        effective_style: EffectiveStyle {
            tone: Tone::Preserve,
            format: Format::Preserve,
            length: Length::Preserve,
            locale: "en-US".into(),
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        },
        definitions: vec![],
        protected_spans: vec![],
        evidence: vec![],
        capabilities: vec![],
        connection: Connection {
            connection_profile_id: "bench".into(),
            model_profile_revision: 1,
            tokenizer_revision: "bench".into(),
            approved_origin: "https://api.openai.com".into(),
            credential_reference: None,
            route_consent_reference: "bench".into(),
            context_tokens: 131_072,
            output_tokens: 2048,
        },
    };
    struct Budget;
    impl WireBudget for Budget {
        fn count_tokens(&self, p: &str, d: &str, s: &str, _: &str) -> Option<u32> {
            Some(((p.len() + d.len() + s.len()) / 3) as u32)
        }
    }
    match compile(request, &identity, &policy, &Budget).map_err(|e| e.to_string())? {
        Compilation::Prepared(prepared) => Ok(prepared.policy().len() + prepared.payload().len()),
        Compilation::Bypass { text, .. } => Ok(text.len()),
    }
}
async fn net_cold_warm(
    iters: usize,
) -> Result<(Vec<Duration>, Vec<Duration>), Box<dyn std::error::Error>> {
    let url = jargon_direct_api::ORIGIN;
    let build = || {
        reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()
    };
    let mut cold = Vec::new();
    for _ in 0..iters {
        let client = build()?;
        let begin = Instant::now();
        let response = client.head(url).send().await?;
        let _ = response.bytes().await;
        cold.push(begin.elapsed());
    }
    let client = build()?;
    let _ = client.head(url).send().await?.bytes().await;
    let mut warm = Vec::new();
    for _ in 0..iters {
        let begin = Instant::now();
        let response = client.head(url).send().await?;
        let _ = response.bytes().await;
        warm.push(begin.elapsed());
    }
    Ok((cold, warm))
}
