//! Engine-native spelling context, frozen at session start. Never a substitution
//! dictionary or post-recognition correction pass. Contents are not loggable.
use crate::{Result, SpeechError, SpeechService};

// A UTF-8 byte budget also bounds byte-level tokenizer input below Whisper's
// 224-token prompt context. No hidden instructions or transcript are appended.
pub const MAX_HINT_PROMPT_BYTES: usize = 220;
pub const MAX_HINTS: usize = 32;
#[derive(Clone)]
pub struct FrozenRecognitionHints {
    model_id: String,
    prompt: Option<String>,
    count: u32,
}
impl FrozenRecognitionHints {
    pub fn new(model_id: &str, spellings: &[String]) -> Result<Self> {
        let artifact = SpeechService::artifact(model_id)?;
        let prompt = validate_spellings(spellings)?;
        validate_prompt(model_id, prompt.as_deref())?;
        debug_assert!(prompt.is_none() || artifact.supports_initial_prompt);
        Ok(Self {
            model_id: model_id.into(),
            prompt,
            count: spellings.len() as u32,
        })
    }
    pub fn model_id(&self) -> &str {
        &self.model_id
    }
    pub fn count(&self) -> u32 {
        self.count
    }
    pub(crate) fn prompt(&self) -> Option<&str> {
        self.prompt.as_deref()
    }
}
pub fn validate_spellings(spellings: &[String]) -> Result<Option<String>> {
    if spellings.len() > MAX_HINTS {
        return Err(SpeechError::InvalidHints);
    }
    let mut normalized = std::collections::HashSet::new();
    for spelling in spellings {
        if spelling.is_empty()
            || spelling.trim() != spelling
            || spelling.len() > 64
            || !spelling
                .chars()
                .all(|c| c.is_alphanumeric() || " '-.’/+&_".contains(c))
            || !spelling.chars().any(char::is_alphanumeric)
        {
            return Err(SpeechError::InvalidHints);
        }
        let key = spelling
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if !normalized.insert(key) {
            return Err(SpeechError::ConflictingHints);
        }
    }
    let prompt = spellings.join(", ");
    if prompt.len() > MAX_HINT_PROMPT_BYTES {
        return Err(SpeechError::InvalidHints);
    }
    Ok((!prompt.is_empty()).then_some(prompt))
}
pub(crate) fn validate_prompt(model_id: &str, prompt: Option<&str>) -> Result<()> {
    let artifact = SpeechService::artifact(model_id)?;
    if let Some(prompt) = prompt.filter(|p| !p.is_empty()) {
        if !artifact.supports_initial_prompt {
            return Err(SpeechError::UnsupportedCapability("initial_prompt".into()));
        }
        if prompt.len() > MAX_HINT_PROMPT_BYTES
            || prompt.contains('\0')
            || prompt.chars().any(char::is_control)
        {
            return Err(SpeechError::InvalidHints);
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PARAKEET_ID, WHISPER_ID};
    #[test]
    fn capabilities_bounds_and_conflicts_are_enforced_without_substitution() {
        assert!(FrozenRecognitionHints::new(PARAKEET_ID, &[]).is_ok());
        assert!(matches!(
            FrozenRecognitionHints::new(PARAKEET_ID, &["Bower Hall".into()]),
            Err(SpeechError::UnsupportedCapability(_))
        ));
        let mut words = vec!["Bower Hall".into(), "Parakeet".into()];
        let frozen = FrozenRecognitionHints::new(WHISPER_ID, &words).unwrap();
        words[0] = "Bauer Hall".into();
        assert_eq!(frozen.prompt(), Some("Bower Hall, Parakeet"));
        assert_eq!(frozen.count(), 2);
        assert!(matches!(
            FrozenRecognitionHints::new(WHISPER_ID, &["OpenAI".into(), "openai".into()]),
            Err(SpeechError::ConflictingHints)
        ));
        for invalid in ["", " trailing ", "hello\0world", "hello\nworld", "<token>"] {
            assert!(FrozenRecognitionHints::new(WHISPER_ID, &[invalid.into()]).is_err());
        }
        assert!(FrozenRecognitionHints::new(WHISPER_ID, &["x".repeat(65)]).is_err());
        assert!(FrozenRecognitionHints::new(
            WHISPER_ID,
            &(0..32)
                .map(|i| format!("Long spelling {i}"))
                .collect::<Vec<_>>()
        )
        .is_err());
    }
}
