//! JSON command payloads: size-bounded decoding and response encoding.
use serde::de::DeserializeOwned;

/// Decodes `payload` once it is known to be at most `limit` bytes. A longer payload fails with
/// `too_big` before it is parsed; one that does not decode as `T` fails with `bad`.
pub fn decode_bounded<T: DeserializeOwned, E>(
    payload: &str,
    limit: usize,
    too_big: E,
    bad: E,
) -> Result<T, E> {
    if payload.len() > limit {
        return Err(too_big);
    }
    serde_json::from_str(payload).map_err(|_| bad)
}

/// Encodes a command response; `failure` is the message when it cannot be encoded.
pub fn encode(value: impl serde::Serialize, failure: &str) -> Result<serde_json::Value, String> {
    serde_json::to_value(value).map_err(|_| failure.to_string())
}

#[cfg(test)]
mod tests {
    use super::decode_bounded;

    #[test]
    fn a_payload_over_the_limit_is_refused_before_it_is_parsed() {
        let decoded: Result<u32, &str> = decode_bounded("12345", 4, "too big", "bad");
        assert_eq!(decoded, Err("too big"));
    }

    #[test]
    fn a_payload_within_the_limit_decodes_or_names_the_bad_input() {
        assert_eq!(
            decode_bounded::<u32, &str>("1234", 4, "too big", "bad"),
            Ok(1234)
        );
        assert_eq!(
            decode_bounded::<u32, &str>("\"x\"", 4, "too big", "bad"),
            Err("bad")
        );
    }
}
