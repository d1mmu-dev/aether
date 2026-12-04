//! The remote machine-learning protocol (M12, D-395), shared by `aether ml` (the server, usually on
//! a GPU machine) and the hub that calls it. Modelled on Immich's machine-learning server: a
//! `GET /ping` health check and one inference route, nothing to configure but the URL.
//!
//! The hub decodes the audio and computes the CLAP mel windows itself, so the server only runs the
//! model and needs no access to the library: `POST /clap/audio` takes 1 to
//! [`MAX_CLAP_WINDOWS`] windows of `1001 x 64` little-endian `f32` and answers one raw 512-value
//! model output per window, in the same order, also little-endian `f32`. Each window is inferred
//! on its own, exactly as the hub does locally, so a remote vector equals a local one on the same
//! provider.
//!
//! With `AETHER_ML_API_KEY` set, both routes require `Authorization: Bearer <key>` and answer 401
//! otherwise; the hub sends the key from its settings.

use serde::{Deserialize, Serialize};

use crate::clap::{CLAP_EMBEDDING_DIM, MAX_CLAP_WINDOWS};
use crate::onnx::CLAP_MEL_FRAMES;

/// The health check: answers [`Info`].
pub const PING: &str = "ping";
/// CLAP audio inference.
pub const CLAP_AUDIO: &str = "clap/audio";
/// What [`Info::service`] must say.
pub const SERVICE: &str = "aether-ml";
/// Bumped when the wire format changes; the hub uses only servers speaking its version.
pub const PROTOCOL: u32 = 1;

/// The shortest API key `aether ml` accepts (`AETHER_ML_API_KEY`).
pub const MIN_API_KEY_CHARS: usize = 16;
/// The longest API key.
pub const MAX_API_KEY_CHARS: usize = 200;

/// Why `key` cannot be an API key: it travels in an HTTP header, so visible ASCII only.
pub fn check_api_key(key: &str) -> Result<(), String> {
    let n = key.chars().count();
    if !(MIN_API_KEY_CHARS..=MAX_API_KEY_CHARS).contains(&n) {
        return Err(format!(
            "the API key must be {MIN_API_KEY_CHARS} to {MAX_API_KEY_CHARS} characters"
        ));
    }
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("the API key may hold only visible ASCII characters, no spaces".into());
    }
    Ok(())
}

/// Values in one mel window.
pub const WINDOW_VALUES: usize = CLAP_MEL_FRAMES * 64;
/// Bytes in one mel window.
pub const WINDOW_BYTES: usize = WINDOW_VALUES * 4;
/// The largest request body.
pub const MAX_BODY_BYTES: usize = WINDOW_BYTES * MAX_CLAP_WINDOWS;

/// `GET /ping`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub service: String,
    pub protocol: u32,
    /// The CLAP audio model the server runs.
    pub model_id: String,
    /// Its SHA-256, lowercase hex: the hub refuses a server whose model differs from its own, so
    /// vectors of two models never mix.
    pub model_sha256: String,
    /// `cuda` or `cpu`, as the server's session actually runs.
    pub provider: String,
}

impl Info {
    /// Why the hub cannot use a server answering `self`, or `None` when it can.
    pub fn mismatch(&self, model_sha256: &str) -> Option<String> {
        if self.service != SERVICE {
            return Some(format!(
                "not an Aether ML server (service {:?})",
                self.service
            ));
        }
        if self.protocol != PROTOCOL {
            return Some(format!(
                "protocol {} is not supported (this server speaks {PROTOCOL})",
                self.protocol
            ));
        }
        if !self.model_sha256.eq_ignore_ascii_case(model_sha256) {
            return Some(format!(
                "it runs a different model ({} {})",
                self.model_id, self.model_sha256
            ));
        }
        None
    }
}

/// Lowercase hex of a SHA-256.
pub fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Little-endian bytes of `values`.
pub fn encode(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The mel windows of a request body and how many there are.
pub fn decode_windows(body: &[u8]) -> Result<(Vec<f32>, usize), String> {
    if body.is_empty() || body.len() % WINDOW_BYTES != 0 {
        return Err(format!(
            "the body must hold whole mel windows of {WINDOW_BYTES} bytes"
        ));
    }
    let windows = body.len() / WINDOW_BYTES;
    if windows > MAX_CLAP_WINDOWS {
        return Err(format!("at most {MAX_CLAP_WINDOWS} windows per request"));
    }
    let values = floats(body);
    if values.iter().any(|v| !v.is_finite()) {
        return Err("the mel windows hold a non-finite value".into());
    }
    Ok((values, windows))
}

/// The model outputs of a response body for `windows` windows.
pub fn decode_outputs(
    body: &[u8],
    windows: usize,
) -> Result<Vec<[f32; CLAP_EMBEDDING_DIM]>, String> {
    if body.len() != windows * CLAP_EMBEDDING_DIM * 4 {
        return Err(format!(
            "expected {} bytes for {windows} vectors, got {}",
            windows * CLAP_EMBEDDING_DIM * 4,
            body.len()
        ));
    }
    let values = floats(body);
    if values.iter().any(|v| !v.is_finite()) {
        return Err("the answer holds a non-finite value".into());
    }
    Ok(values
        .chunks_exact(CLAP_EMBEDDING_DIM)
        .map(|c| c.try_into().expect("chunks of the vector length"))
        .collect())
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> Info {
        Info {
            service: SERVICE.into(),
            protocol: PROTOCOL,
            model_id: "music_audio".into(),
            model_sha256: "ab".repeat(32),
            provider: "cuda".into(),
        }
    }

    #[test]
    fn windows_round_trip_and_bad_bodies_are_refused() {
        let values: Vec<f32> = (0..WINDOW_VALUES * 2).map(|i| i as f32 * 0.5).collect();
        let (back, n) = decode_windows(&encode(&values)).unwrap();
        assert_eq!((back, n), (values, 2));
        assert!(decode_windows(&[]).is_err());
        assert!(decode_windows(&[0; WINDOW_BYTES + 4]).is_err());
        assert!(decode_windows(&vec![0; WINDOW_BYTES * (MAX_CLAP_WINDOWS + 1)]).is_err());
        let mut nan = vec![0.0f32; WINDOW_VALUES];
        nan[7] = f32::NAN;
        assert!(decode_windows(&encode(&nan)).is_err());
    }

    #[test]
    fn outputs_round_trip_with_the_exact_length() {
        let values: Vec<f32> = (0..CLAP_EMBEDDING_DIM * 3).map(|i| i as f32).collect();
        let vectors = decode_outputs(&encode(&values), 3).unwrap();
        assert_eq!(vectors.len(), 3);
        assert_eq!(vectors[2][0], (CLAP_EMBEDDING_DIM * 2) as f32);
        assert!(decode_outputs(&encode(&values), 2).is_err());
    }

    #[test]
    fn a_server_with_another_model_or_protocol_is_refused() {
        assert_eq!(info().mismatch(&"AB".repeat(32)), None);
        assert!(
            info()
                .mismatch(&"cd".repeat(32))
                .unwrap()
                .contains("different model")
        );
        let old = Info {
            protocol: 0,
            ..info()
        };
        assert!(
            old.mismatch(&"ab".repeat(32))
                .unwrap()
                .contains("protocol 0")
        );
        let other = Info {
            service: "immich".into(),
            ..info()
        };
        assert!(
            other
                .mismatch(&"ab".repeat(32))
                .unwrap()
                .contains("not an Aether ML server")
        );
        assert_eq!(hex(&[0xab; 32]), "ab".repeat(32));
    }

    #[test]
    fn api_keys_are_long_visible_ascii() {
        assert!(check_api_key("0123456789abcdef").is_ok());
        assert!(check_api_key("short").is_err());
        assert!(check_api_key("0123456789 abcdef").is_err());
        assert!(check_api_key("0123456789abcdeł").is_err());
        assert!(check_api_key(&"x".repeat(MAX_API_KEY_CHARS + 1)).is_err());
    }
}
