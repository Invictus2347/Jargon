use serde::{Deserialize, Serialize};

pub const WHISPER_ID: &str = "whisper-small-f16";
pub const PARAKEET_ID: &str = "parakeet-tdt-0.6b-v3-int8";
pub const WHISPER_MEDIUM_ID: &str = "whisper-medium-q4_1";
pub const WHISPER_TURBO_ID: &str = "whisper-large-v3-turbo-f16";
pub const WHISPER_LARGE_ID: &str = "whisper-large-v3-q5_0";
pub(crate) const ARCHIVE_PREFIX: &str = "parakeet-tdt-0.6b-v3-int8";
pub(crate) const MANIFEST_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SpeechEngine {
    ParakeetOnnx,
    WhisperCpp,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ArtifactFormat {
    TarGzip,
    Ggml,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCapabilities {
    pub language_selection: bool,
    pub translation_to_english: bool,
    pub initial_prompt: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechModelArtifact {
    pub id: &'static str,
    pub name: &'static str,
    pub engine: SpeechEngine,
    pub format: ArtifactFormat,
    pub native_capabilities: NativeCapabilities,
    pub supports_initial_prompt: bool,
    pub version: &'static str,
    pub runtime: &'static str,
    pub quantization: &'static str,
    pub download_url: &'static str,
    pub sha256: &'static str,
    pub download_bytes: u64,
    pub installed_bytes: u64,
    pub required_free_bytes: u64,
    pub license: &'static str,
    pub license_url: &'static str,
    pub model_card_url: &'static str,
    pub languages: &'static [&'static str],
    pub sample_rate: u32,
    pub supports_streaming: bool,
    pub supports_translation: bool,
    pub supports_language_selection: bool,
    pub supports_language_detection: bool,
    pub qualification: &'static str,
    /// 0-100 relative meters shown on the Models page. The values follow Handy's
    /// MIT-licensed catalog for the same artifacts; see THIRD-PARTY-NOTICES.md.
    pub speed_score: u8,
    pub accuracy_score: u8,
    pub recommended: bool,
    pub summary: &'static str,
}

const WHISPER_LANGUAGES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su",
];

pub static CATALOG: [SpeechModelArtifact; 5] = [SpeechModelArtifact {
    id: PARAKEET_ID,
    name: "Parakeet V3 INT8",
    engine:SpeechEngine::ParakeetOnnx, format:ArtifactFormat::TarGzip,
    native_capabilities:NativeCapabilities{language_selection:false,translation_to_english:false,initial_prompt:false},
    supports_initial_prompt:false,
    version: "nvidia/parakeet-tdt-0.6b-v3 / ONNX INT8 archive 43d37191",
    runtime: "transcribe-rs 0.3.8 / ONNX Runtime",
    quantization: "INT8",
    download_url: "https://github.com/Invictus2347/Jargon/releases/download/models-v1/parakeet-v3-int8.tar.gz",
    sha256: "43d37191602727524a7d8c6da0eef11c4ba24320f5b4730f1a2497befc2efa77",
    download_bytes: 478_517_071,
    installed_bytes: 670_619_803,
    required_free_bytes: 1_283_354_602,
    license: "CC-BY-4.0 (model); MIT (transcribe-rs); MIT (ONNX Runtime)",
    license_url: "https://creativecommons.org/licenses/by/4.0/",
    model_card_url: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
    languages: &[
        "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt",
        "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
    ],
    sample_rate: 16_000,
    supports_streaming: false,
    supports_translation: false,
    supports_language_selection: false,
    supports_language_detection: true,
    qualification:
        "Pinned artifact. Behaviour with a live microphone depends on the device.",
    speed_score: 85,
    accuracy_score: 80,
    recommended: true,
    summary: "Fast and accurate",
},SpeechModelArtifact {
    id:WHISPER_ID,name:"Whisper Small",engine:SpeechEngine::WhisperCpp,format:ArtifactFormat::Ggml,
    native_capabilities:NativeCapabilities{language_selection:true,translation_to_english:true,initial_prompt:true},
    supports_initial_prompt:true,
    version:"OpenAI Whisper Small multilingual / GGML F16 1be3a9b2",
    runtime:"transcribe-rs 0.3.8 / whisper-rs 0.16.0 / whisper.cpp 1.8.3 / CPU",
    quantization:"F16",download_url:"https://github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-small.bin",
    sha256:"1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    download_bytes:487_601_967,installed_bytes:487_601_967,required_free_bytes:1_109_421_662,
    license:"MIT (OpenAI Whisper, whisper.cpp, transcribe-rs); Unlicense (whisper-rs)",
    license_url:"https://github.com/openai/whisper/blob/main/LICENSE",
    model_card_url:"https://huggingface.co/ggerganov/whisper.cpp",
    languages:WHISPER_LANGUAGES,
    sample_rate:16000,supports_streaming:false,supports_translation:false,supports_language_selection:false,supports_language_detection:true,
    qualification:"Local batch transcription; bounded engine-native spelling hints are available; language/translation controls remain unavailable. Tested on one device; no general quality claim.",
    speed_score:85,accuracy_score:60,recommended:false,summary:"Light and quick",
},
whisper_variant(WhisperVariant {
    id: WHISPER_MEDIUM_ID,
    name: "Whisper Medium",
    quantization: "Q4_1",
    version: "GGML Q4_1 79283fc1",
    download_url: "https://github.com/Invictus2347/Jargon/releases/download/models-v1/whisper-medium-q4_1.bin",
    files: WHISPER_MEDIUM_FILES,
    speed_score: 60,
    accuracy_score: 75,
    summary: "Balanced",
}),
whisper_variant(WhisperVariant {
    id: WHISPER_TURBO_ID,
    name: "Whisper Large Turbo",
    quantization: "F16",
    version: "GGML F16 1fc70f77",
    download_url: "https://github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-large-v3-turbo.bin",
    files: WHISPER_TURBO_FILES,
    speed_score: 40,
    accuracy_score: 80,
    summary: "High accuracy",
}),
whisper_variant(WhisperVariant {
    id: WHISPER_LARGE_ID,
    name: "Whisper Large",
    quantization: "Q5_0",
    version: "GGML Q5_0 d75795ec",
    download_url: "https://github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-large-v3-q5_0.bin",
    files: WHISPER_LARGE_FILES,
    speed_score: 30,
    accuracy_score: 85,
    summary: "Most accurate",
}),
];

/// What differs between the single-file whisper.cpp artifacts.
struct WhisperVariant {
    id: &'static str,
    name: &'static str,
    quantization: &'static str,
    version: &'static str,
    download_url: &'static str,
    files: &'static [(&'static str, u64, &'static str)],
    speed_score: u8,
    accuracy_score: u8,
    summary: &'static str,
}
/// Single-file whisper.cpp artifacts differ only by file, size and meters.
const fn whisper_variant(v: WhisperVariant) -> SpeechModelArtifact {
    let WhisperVariant {
        id,
        name,
        quantization,
        version,
        download_url,
        files,
        speed_score,
        accuracy_score,
        summary,
    } = v;
    SpeechModelArtifact{
        id,name,engine:SpeechEngine::WhisperCpp,format:ArtifactFormat::Ggml,
        native_capabilities:NativeCapabilities{language_selection:true,translation_to_english:true,initial_prompt:true},
        supports_initial_prompt:true,
        version,
        runtime:"transcribe-rs 0.3.8 / whisper-rs 0.16.0 / whisper.cpp 1.8.3 / CPU",
        quantization,
        download_url,
        sha256:files[0].2,
        download_bytes:files[0].1,installed_bytes:files[0].1,required_free_bytes:files[0].1*2+134_217_728,
        license:"MIT (OpenAI Whisper, whisper.cpp, transcribe-rs); Unlicense (whisper-rs)",
        license_url:"https://github.com/openai/whisper/blob/main/LICENSE",
        model_card_url:"https://huggingface.co/ggerganov/whisper.cpp",
        languages:WHISPER_LANGUAGES,
        sample_rate:16000,supports_streaming:false,supports_translation:false,supports_language_selection:false,supports_language_detection:true,
        qualification:"Pinned artifact; not tested locally. Language and translation controls remain unavailable.",
        speed_score,accuracy_score,recommended:false,summary,
    }
}

pub(crate) fn files(
    artifact: &SpeechModelArtifact,
) -> &'static [(&'static str, u64, &'static str)] {
    match artifact.engine {
        SpeechEngine::ParakeetOnnx => FILES,
        SpeechEngine::WhisperCpp => match artifact.id {
            WHISPER_MEDIUM_ID => WHISPER_MEDIUM_FILES,
            WHISPER_TURBO_ID => WHISPER_TURBO_FILES,
            WHISPER_LARGE_ID => WHISPER_LARGE_FILES,
            _ => WHISPER_FILES,
        },
    }
}
pub(crate) const WHISPER_MEDIUM_FILES: &[(&str, u64, &str)] = &[(
    "whisper-medium-q4_1.bin",
    491_852_915,
    "79283fc1f9fe12ca3248543fbd54b73292164d8df5a16e095e2bceeaaabddf57",
)];
pub(crate) const WHISPER_TURBO_FILES: &[(&str, u64, &str)] = &[(
    "ggml-large-v3-turbo.bin",
    1_624_555_275,
    "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
)];
pub(crate) const WHISPER_LARGE_FILES: &[(&str, u64, &str)] = &[(
    "ggml-large-v3-q5_0.bin",
    1_081_140_203,
    "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
)];
pub(crate) const WHISPER_FILES: &[(&str, u64, &str)] = &[(
    "ggml-small.bin",
    487_601_967,
    "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
)];

pub(crate) const FILES: &[(&str, u64, &str)] = &[
    (
        "encoder-model.int8.onnx",
        652183999,
        "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
    ),
    (
        "nemo128.onnx",
        139764,
        "a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f",
    ),
    (
        "config.json",
        97,
        "666903c76b9798caf2c210afd4f6cd60b08a8dbf9800ec8d7a3bc0d2148ac466",
    ),
    (
        "decoder_joint-model.int8.onnx",
        18202004,
        "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
    ),
    (
        "vocab.txt",
        93939,
        "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn engines_have_distinct_formats_and_truthful_exposed_capabilities() {
        assert_eq!(CATALOG[0].engine, SpeechEngine::ParakeetOnnx);
        assert_eq!(CATALOG[1].engine, SpeechEngine::WhisperCpp);
        assert_eq!(CATALOG[1].languages.len(), 99);
        assert_eq!(files(&CATALOG[1]).len(), 1);
        assert_eq!(files(&CATALOG[1])[0].2, CATALOG[1].sha256);
        assert!(CATALOG[1].native_capabilities.initial_prompt);
        assert!(CATALOG
            .iter()
            .all(|a| !a.supports_streaming && !a.supports_translation));
        assert!(!CATALOG[0].supports_initial_prompt);
        assert!(CATALOG[1].supports_initial_prompt);
    }
    #[test]
    fn every_model_is_pinned_to_an_https_url_hash_and_size() {
        let mut ids = std::collections::HashSet::new();
        let mut urls = std::collections::HashSet::new();
        for model in &CATALOG {
            assert!(ids.insert(model.id), "duplicate id {}", model.id);
            assert!(urls.insert(model.download_url), "duplicate url");
            assert!(
                model.download_url.starts_with(
                    "https://github.com/Invictus2347/Jargon/releases/download/models-v1/"
                ),
                "{} must download from this project's model release over https",
                model.id
            );
            assert_eq!(model.sha256.len(), 64, "{}", model.id);
            assert!(model
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            assert!(model.download_bytes > 0 && model.installed_bytes > 0);
            assert!(model.required_free_bytes >= model.download_bytes + model.installed_bytes);
            assert!(!model.languages.is_empty() && !model.name.is_empty());
            assert!(!model.summary.is_empty());
            assert!(model.speed_score <= 100 && model.accuracy_score <= 100);
            let files = files(model);
            assert!(!files.is_empty());
            for (name, size, hash) in files {
                assert!(!name.contains('/') && *size > 0 && hash.len() == 64);
            }
            if model.format == ArtifactFormat::Ggml {
                // Single-file artifacts: the archive hash IS the file hash.
                assert_eq!(files.len(), 1);
                assert_eq!(files[0].2, model.sha256);
                assert_eq!(files[0].1, model.download_bytes);
                assert!(model.download_url.ends_with(files[0].0));
            }
        }
    }
    #[test]
    fn exactly_one_model_is_recommended_and_it_is_the_default_parakeet() {
        let recommended: Vec<_> = CATALOG.iter().filter(|m| m.recommended).collect();
        assert_eq!(recommended.len(), 1);
        assert_eq!(recommended[0].id, PARAKEET_ID);
    }
    #[test]
    fn hints_are_rejected_by_unsupported_engine() {
        let d = tempfile::tempdir().unwrap();
        let s = crate::SpeechService::new(d.path()).unwrap();
        for model in &CATALOG {
            assert!(s.validate_initial_prompt(model.id, None).is_ok());
            assert_eq!(
                s.validate_initial_prompt(model.id, Some("Bower Hall"))
                    .is_ok(),
                model.supports_initial_prompt
            );
        }
    }
}
