//! Text vectors of fixed prompts, kept on disk (D-409). They change only with the text model
//! and tokenizer, and computing them at every start loads the ~700 MB text encoder.
use super::readings::PromptIdentity;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// `<data_dir>/cache/clap-text/prompts-<key>.f32`, keyed by the model pins and the prompts.
fn path(data_dir: &Path, identity: &PromptIdentity, prompts: &[&str]) -> PathBuf {
    let mut h = Sha256::new();
    h.update(identity.text_sha256);
    h.update(identity.tokenizer_sha256);
    for p in prompts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    let key: String = h.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    data_dir
        .join("cache/clap-text")
        .join(format!("prompts-{key}.f32"))
}

/// The stored vectors of `prompts`, or `None` when absent or not whole.
pub fn load(
    data_dir: &Path,
    identity: &PromptIdentity,
    prompts: &[&str],
) -> Option<Vec<[f32; 512]>> {
    let bytes = std::fs::read(path(data_dir, identity, prompts)).ok()?;
    if bytes.len() != prompts.len() * 512 * 4 {
        return None;
    }
    let vectors: Vec<[f32; 512]> = bytes
        .as_chunks::<{ 512 * 4 }>()
        .0
        .iter()
        .map(|v| {
            std::array::from_fn(|i| f32::from_le_bytes(v[i * 4..i * 4 + 4].try_into().unwrap()))
        })
        .collect();
    vectors
        .iter()
        .flatten()
        .all(|f| f.is_finite())
        .then_some(vectors)
}

/// Stores the vectors of `prompts`; a failure only means they are computed again next start.
pub fn store(data_dir: &Path, identity: &PromptIdentity, prompts: &[&str], vectors: &[[f32; 512]]) {
    let path = path(data_dir, identity, prompts);
    let bytes: Vec<u8> = vectors
        .iter()
        .flatten()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let tmp = path.with_extension("tmp");
    let written = std::fs::create_dir_all(path.parent().expect("a cache directory"))
        .and_then(|()| std::fs::write(&tmp, &bytes))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(error) = written {
        tracing::warn!(%error, path = %path.display(), "could not store the prompt vectors");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_vectors_load_back_only_for_the_same_model_and_prompts() {
        let dir = tempfile::tempdir().unwrap();
        let id = PromptIdentity {
            sound: aether_db::vibe::MATCHING_SOUND,
            text_sha256: [1; 32],
            tokenizer_sha256: [2; 32],
        };
        let mut v = [0.0; 512];
        v[3] = 0.5;
        assert!(load(dir.path(), &id, &["a", "b"]).is_none());
        store(dir.path(), &id, &["a", "b"], &[v, v]);
        assert_eq!(load(dir.path(), &id, &["a", "b"]), Some(vec![v, v]));
        assert!(load(dir.path(), &id, &["a", "c"]).is_none());
        let other = PromptIdentity {
            text_sha256: [9; 32],
            ..id.clone()
        };
        assert!(load(dir.path(), &other, &["a", "b"]).is_none());
        // A cut file is not used.
        let file = path(dir.path(), &id, &["a", "b"]);
        std::fs::write(&file, &std::fs::read(&file).unwrap()[..100]).unwrap();
        assert!(load(dir.path(), &id, &["a", "b"]).is_none());
    }
}
