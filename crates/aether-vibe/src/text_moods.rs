//! Aether's own mood heads (M12, owner decision 2026-12-02 and 2026-12-03): built from text, not
//! trained on private data. Each mood has three short descriptions; the CLAP music text model turns
//! them into vectors in the same space as the sound vectors. A mood's head is the mean of its three
//! (unit) text vectors minus the mean over all moods, so what every description shares ("this is
//! music") cancels and only what sets the mood apart is left.
//!
//! The scores are only ever read against the library's own mean and spread (`RECIPE_LINE`), so the
//! bias is 0 and the scale does not matter.

use sha2::{Digest, Sha256};

use crate::CLAP_DIMS;
use crate::mood_heads::{MOODS, MoodHead, MoodHeads};

/// Three descriptions per mood, in [`MOODS`] order. Changing a word changes the version, and every
/// track is scored again.
pub const PROMPTS: [(&str, [&str; 3]); 22] = [
    (
        "happy",
        [
            "happy cheerful music",
            "joyful bright upbeat song",
            "feel-good positive music",
        ],
    ),
    (
        "fun_quirky",
        [
            "fun quirky playful music",
            "whimsical silly novelty song",
            "cheeky bouncy lighthearted tune",
        ],
    ),
    (
        "uplifting",
        [
            "uplifting inspiring music",
            "hopeful soaring anthem",
            "euphoric emotional rising song",
        ],
    ),
    (
        "sad",
        [
            "sad melancholic music",
            "sorrowful heartbreak ballad",
            "mournful tearful song",
        ],
    ),
    (
        "nostalgic",
        [
            "nostalgic wistful music",
            "bittersweet song about the past",
            "sentimental retro music full of memories",
        ],
    ),
    (
        "dark",
        [
            "dark ominous music",
            "brooding sinister atmosphere",
            "gloomy menacing heavy sound",
        ],
    ),
    (
        "trippy",
        [
            "trippy psychedelic music",
            "hypnotic swirling hallucinatory sound",
            "spacey mind-bending experimental music",
        ],
    ),
    (
        "calm",
        [
            "calm peaceful relaxing music",
            "gentle quiet soothing song",
            "tranquil slow mellow music",
        ],
    ),
    (
        "dreamy",
        [
            "dreamy ethereal music",
            "hazy floating ambient textures",
            "soft shimmering song drenched in reverb",
        ],
    ),
    (
        "energetic",
        [
            "energetic high-energy music",
            "fast intense upbeat track",
            "lively powerful music with a strong beat",
        ],
    ),
    (
        "aggressive",
        [
            "aggressive angry music",
            "loud furious heavy distorted sound",
            "violent shouting intense metal",
        ],
    ),
    (
        "epic",
        [
            "epic cinematic orchestral music",
            "grand dramatic heroic soundtrack",
            "majestic powerful climax",
        ],
    ),
    (
        "party",
        [
            "party dance music",
            "club banger for dancing",
            "festive crowd-pleasing dance track",
        ],
    ),
    (
        "groovy",
        [
            "groovy funky music",
            "funk bassline with a tight groove",
            "soulful rhythmic swinging groove",
        ],
    ),
    (
        "romantic",
        [
            "romantic love song",
            "tender intimate love ballad",
            "sweet affectionate romantic music",
        ],
    ),
    (
        "sexy",
        [
            "sexy sensual music",
            "seductive slow sultry rhythm and blues",
            "smooth sensual late-night groove",
        ],
    ),
    (
        "summer",
        [
            "summer sunny beach music",
            "warm carefree summertime song",
            "tropical holiday music",
        ],
    ),
    (
        "night",
        [
            "late night music",
            "nocturnal moody music for the city at night",
            "music for the small hours",
        ],
    ),
    (
        "driving",
        [
            "music for driving on the highway",
            "road trip song",
            "steady cruising music for the open road",
        ],
    ),
    (
        "workout",
        [
            "workout gym music",
            "high-tempo training motivation track",
            "pumping music for running and exercise",
        ],
    ),
    (
        "focus",
        [
            "focus music for studying",
            "steady unobtrusive background music for concentration",
            "minimal instrumental music for working",
        ],
    ),
    (
        "sleep",
        [
            "sleep music",
            "very soft slow lullaby for falling asleep",
            "quiet ambient drone for rest",
        ],
    ),
];

/// How many text vectors [`heads`] needs: every description of every mood, in order.
pub const PROMPT_COUNT: usize = 22 * 3;

/// Identifies the heads: the descriptions and the text model they went through.
pub fn version(text_model_sha256: &[u8; 32]) -> String {
    let mut h = Sha256::new();
    h.update(b"aether-text-moods-v1\0");
    h.update(text_model_sha256);
    for (mood, prompts) in PROMPTS {
        h.update(mood.as_bytes());
        for p in prompts {
            h.update(b"\0");
            h.update(p.as_bytes());
        }
        h.update(b"\n");
    }
    let digest = h.finalize();
    let hex: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("aether-text-moods-v1-{hex}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMoodsError(pub String);

/// The heads from the text vectors of [`PROMPTS`] (flattened, [`PROMPT_COUNT`] of them).
pub fn heads(
    vectors: &[[f32; CLAP_DIMS]],
    text_model_sha256: &[u8; 32],
    sound_model: &str,
) -> Result<MoodHeads, TextMoodsError> {
    if vectors.len() != PROMPT_COUNT {
        return Err(TextMoodsError(format!(
            "{} text vectors, {PROMPT_COUNT} expected",
            vectors.len()
        )));
    }
    let unit = |v: &[f32; CLAP_DIMS]| -> Result<Vec<f64>, TextMoodsError> {
        let n = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        if !n.is_finite() || n == 0.0 {
            return Err(TextMoodsError(
                "a text vector is empty or not finite".into(),
            ));
        }
        Ok(v.iter().map(|x| f64::from(*x) / n).collect())
    };
    let mut centres = Vec::with_capacity(MOODS.len());
    for chunk in vectors.chunks(3) {
        let mut c = vec![0.0; CLAP_DIMS];
        for v in chunk {
            for (a, b) in c.iter_mut().zip(unit(v)?) {
                *a += b / 3.0;
            }
        }
        centres.push(c);
    }
    let mut mean = vec![0.0; CLAP_DIMS];
    for c in &centres {
        for (a, b) in mean.iter_mut().zip(c) {
            *a += b / MOODS.len() as f64;
        }
    }
    let heads = centres
        .into_iter()
        .map(|c| MoodHead {
            weights: c.iter().zip(&mean).map(|(a, b)| a - b).collect(),
            bias: 0.0,
        })
        .collect();
    Ok(MoodHeads {
        version: version(text_model_sha256),
        model: sound_model.to_owned(),
        dims: CLAP_DIMS,
        heads,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_follow_the_mood_order() {
        let names: Vec<&str> = PROMPTS.iter().map(|(m, _)| *m).collect();
        assert_eq!(names, MOODS);
    }

    fn basis(i: usize) -> [f32; CLAP_DIMS] {
        let mut v = [0.0; CLAP_DIMS];
        v[i] = 2.0;
        v
    }

    #[test]
    fn a_head_points_from_the_common_part_to_its_own_mood() {
        // Every description shares axis 0; mood k also has axis k + 1.
        let vectors: Vec<[f32; CLAP_DIMS]> = (0..PROMPT_COUNT)
            .map(|i| {
                let mut v = basis(0);
                v[i / 3 + 1] = 2.0;
                v
            })
            .collect();
        let h = heads(&vectors, &[7; 32], "music_audio").unwrap();
        assert_eq!(h.heads.len(), 22);
        assert_eq!((h.dims, h.model.as_str()), (CLAP_DIMS, "music_audio"));
        for (k, head) in h.heads.iter().enumerate() {
            assert_eq!(head.bias, 0.0);
            // The shared axis cancels out.
            assert!(head.weights[0].abs() < 1e-12, "{k}");
            let best = (0..CLAP_DIMS)
                .max_by(|a, b| head.weights[*a].total_cmp(&head.weights[*b]))
                .unwrap();
            assert_eq!(best, k + 1);
        }
    }

    #[test]
    fn version_follows_the_text_model_and_is_stable() {
        assert_eq!(version(&[1; 32]), version(&[1; 32]));
        assert_ne!(version(&[1; 32]), version(&[2; 32]));
        assert!(version(&[1; 32]).starts_with("aether-text-moods-v1-"));
    }

    #[test]
    fn refuses_a_wrong_count_or_an_empty_vector() {
        assert!(heads(&[basis(0); 3], &[0; 32], "m").is_err());
        let mut v = vec![basis(1); PROMPT_COUNT];
        v[5] = [0.0; CLAP_DIMS];
        assert!(heads(&v, &[0; 32], "m").is_err());
    }
}
