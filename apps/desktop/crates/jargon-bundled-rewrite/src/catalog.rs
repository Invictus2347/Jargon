use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub revision: u32,
    pub download_url: &'static str,
    pub download_bytes: u64,
    pub sha256: &'static str,
    pub license: &'static str,
    pub source_revision: &'static str,
    pub quantization: &'static str,
    pub tokenizer: &'static str,
    pub context_tokens: u32,
    pub output_tokens: u32,
    pub quality_status: &'static str,
    /// One short line for the picker card.
    pub summary: &'static str,
    /// Relative 0-100 picker meters. Estimates from size class, not benchmarks.
    pub speed_score: u8,
    pub quality_score: u8,
    pub recommended: bool,
}
impl ModelProfile {
    /// License text retained beside the installed weights.
    pub(crate) fn license_text(&self) -> &'static [u8] {
        match self.license {
            "MIT" => include_bytes!("mit-microsoft.txt"),
            _ => include_bytes!("apache-2.0.txt"),
        }
    }
}
pub const SMALL_ID: &str = "qwen25-1_5b-q4km-v1";
pub const LARGE_ID: &str = "qwen3-4b-instruct2507-q4km-v1";
pub const RUNTIME_URL:&str="https://github.com/ggml-org/llama.cpp/releases/download/b11046/llama-b11046-bin-macos-arm64.tar.gz";
pub const RUNTIME_BYTES: u64 = 11_157_542;
pub const RUNTIME_HASH: &str = "96623092033e83545cd92316ff63d0378a976a4979735f80a1934cc128efb0ad";
pub const RUNTIME_VERSION: &str = "llama.cpp-b11046-60081bb2b-macos-arm64";
/// Every entry is permissively licensed (Apache-2.0 or MIT) and pinned by
/// revision, size and SHA-256. Jargon downloads from the publisher; it never
/// redistributes weights.
pub const CATALOG: [ModelProfile; 6] = [
    ModelProfile {
        id: LARGE_ID,
        name: "Qwen3 4B",
        revision: 1,
        download_url: "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/a06e946bb6b655725eafa393f4a9745d460374c9/Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
        download_bytes: 2_497_281_120,
        sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
        license: "Apache-2.0",
        source_revision: "a06e946bb6b655725eafa393f4a9745d460374c9",
        quantization: "Q4_K_M",
        tokenizer: "Qwen3 GGUF-embedded tokenizer; hash-bound model",
        context_tokens: 8192,
        output_tokens: 1024,
        quality_status: "experimental",
        summary: "Balanced. A good first choice",
        speed_score: 62,
        quality_score: 68,
        recommended: true,
    },
    ModelProfile {
        id: SMALL_ID,
        name: "Qwen2.5 1.5B",
        revision: 1,
        download_url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/91cad51170dc346986eccefdc2dd33a9da36ead9/qwen2.5-1.5b-instruct-q4_k_m.gguf",
        download_bytes: 1_117_320_736,
        sha256: "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
        license: "Apache-2.0",
        source_revision: "91cad51170dc346986eccefdc2dd33a9da36ead9",
        quantization: "Q4_K_M",
        tokenizer: "Qwen2.5 GGUF-embedded tokenizer; hash-bound model",
        context_tokens: 8192,
        output_tokens: 1024,
        quality_status: "experimental; known structural-result failures",
        summary: "Smallest and fastest. Can miss on longer rewrites",
        speed_score: 90,
        quality_score: 38,
        recommended: false,
    },
    ModelProfile {
        id: "granite-4_0-micro-q4km-v1",
        name: "Granite 4.0 Micro",
        revision: 1,
        download_url: "https://huggingface.co/ibm-granite/granite-4.0-micro-GGUF/resolve/ec48475f0c811d812fbfb61975717a9c36eeb652/granite-4.0-micro-Q4_K_M.gguf",
        download_bytes: 2_099_502_528,
        sha256: "97c417dcc0534b0737c74016fb2af083cb17c3b51eaac621192d23961b7024eb",
        license: "Apache-2.0",
        source_revision: "ec48475f0c811d812fbfb61975717a9c36eeb652",
        quantization: "Q4_K_M",
        tokenizer: "Granite 4.0 GGUF-embedded tokenizer; hash-bound model",
        context_tokens: 8192,
        output_tokens: 1024,
        quality_status: "experimental; untested with Jargon",
        summary: "Light and quick, from IBM",
        speed_score: 72,
        quality_score: 58,
        recommended: false,
    },
    ModelProfile {
        id: "phi-4-mini-instruct-q4km-v1",
        name: "Phi-4 Mini",
        revision: 1,
        download_url: "https://huggingface.co/unsloth/Phi-4-mini-instruct-GGUF/resolve/78eb92a46fc37e6b524df991ed9aca9bc6aa7b80/Phi-4-mini-instruct-Q4_K_M.gguf",
        download_bytes: 2_491_874_272,
        sha256: "88c00229914083cd112853aab84ed51b87bdf6b9ce42f532d8c85c7c63b1730a",
        license: "MIT",
        source_revision: "78eb92a46fc37e6b524df991ed9aca9bc6aa7b80",
        quantization: "Q4_K_M",
        tokenizer: "Phi-4 mini GGUF-embedded tokenizer; hash-bound model",
        context_tokens: 8192,
        output_tokens: 1024,
        quality_status: "experimental; untested with Jargon",
        summary: "Compact, from Microsoft",
        speed_score: 64,
        quality_score: 64,
        recommended: false,
    },
    ModelProfile {
        id: "mistral-7b-instruct-v0_3-q4km-v1",
        name: "Mistral 7B",
        revision: 1,
        download_url: "https://huggingface.co/bartowski/Mistral-7B-Instruct-v0.3-GGUF/resolve/61fd4167fff3ab01ee1cfe0da183fa27a944db48/Mistral-7B-Instruct-v0.3-Q4_K_M.gguf",
        download_bytes: 4_372_812_000,
        sha256: "1270d22c0fbb3d092fb725d4d96c457b7b687a5f5a715abe1e818da303e562b6",
        license: "Apache-2.0",
        source_revision: "61fd4167fff3ab01ee1cfe0da183fa27a944db48",
        quantization: "Q4_K_M",
        tokenizer: "Mistral v0.3 GGUF-embedded tokenizer; hash-bound model",
        context_tokens: 8192,
        output_tokens: 1024,
        quality_status: "experimental; untested with Jargon",
        summary: "Larger and steadier. Wants 16 GB of memory",
        speed_score: 38,
        quality_score: 76,
        recommended: false,
    },
    ModelProfile {
        id: "qwen25-7b-instruct-q4km-v1",
        name: "Qwen2.5 7B",
        revision: 1,
        download_url: "https://huggingface.co/bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/8911e8a47f92bac19d6f5c64a2e2095bd2f7d031/Qwen2.5-7B-Instruct-Q4_K_M.gguf",
        download_bytes: 4_683_074_240,
        sha256: "65b8fcd92af6b4fefa935c625d1ac27ea29dcb6ee14589c55a8f115ceaaa1423",
        license: "Apache-2.0",
        source_revision: "8911e8a47f92bac19d6f5c64a2e2095bd2f7d031",
        quantization: "Q4_K_M",
        tokenizer: "Qwen2.5 GGUF-embedded tokenizer; hash-bound model",
        context_tokens: 8192,
        output_tokens: 1024,
        quality_status: "experimental; untested with Jargon",
        summary: "Most capable here. Wants 16 GB of memory",
        speed_score: 34,
        quality_score: 84,
        recommended: false,
    },
];
#[derive(Deserialize)]
pub(crate) struct RuntimeFile {
    pub name: String,
    pub size: u64,
    pub sha256: Option<String>,
    pub link: Option<String>,
}
#[expect(
    clippy::expect_used,
    reason = "the manifest is compiled in and parsed by the catalog tests, so it cannot fail at run time"
)]
pub(crate) fn runtime_files() -> Vec<RuntimeFile> {
    serde_json::from_str(include_str!("runtime-files.json"))
        .expect("the compiled-in runtime manifest parses")
}
pub(crate) fn profile(id: &str) -> crate::Result<&'static ModelProfile> {
    CATALOG
        .iter()
        .find(|p| p.id == id)
        .ok_or(crate::Error::UnknownModel)
}
