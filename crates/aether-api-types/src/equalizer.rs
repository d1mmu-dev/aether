//! `GET`/`PUT /api/settings/equalizer` (aether-only, D-418): a profile's 10-band graphic equalizer.
//!
//! Every client applies it the same way: one peaking filter per band at [`FREQUENCIES`] with quality
//! [`Q`], the gains in dB, after a pre-amplifier of `preamp` dB. Clients may also lower the level by
//! the highest positive band gain so that boosts do not clip (the web player does).

use serde::{Deserialize, Serialize};

/// Centre frequencies of the bands in Hz, in order (ISO octave bands).
pub const FREQUENCIES: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// Quality factor of every band's peaking filter (about one octave wide).
pub const Q: f32 = 1.41;
/// Gains and the pre-amplifier stay within `-MAX_DB..=MAX_DB`.
pub const MAX_DB: f32 = 12.0;
/// The preset name of hand-set gains.
pub const CUSTOM: &str = "custom";

/// Built-in presets: id and the gain of each band in [`FREQUENCIES`] order.
pub const PRESETS: [(&str, [f32; 10]); 10] = [
    ("flat", [0.0; 10]),
    ("bass", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("treble", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 4.0, 5.0, 6.0]),
    (
        "vocal",
        [-2.0, -2.0, -1.0, 0.0, 2.0, 3.0, 3.0, 2.0, 0.0, -1.0],
    ),
    ("rock", [4.0, 3.0, 2.0, 0.0, -1.0, -1.0, 1.0, 2.0, 3.0, 4.0]),
    (
        "pop",
        [-1.0, 0.0, 2.0, 3.0, 3.0, 2.0, 0.0, -1.0, -1.0, -1.0],
    ),
    ("jazz", [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0]),
    (
        "classical",
        [3.0, 2.0, 1.0, 0.0, 0.0, 0.0, -1.0, -1.0, 1.0, 2.0],
    ),
    (
        "electronic",
        [5.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 1.0, 4.0, 5.0],
    ),
    (
        "loudness",
        [5.0, 3.0, 0.0, 0.0, -1.0, 0.0, -1.0, 0.0, 3.0, 4.0],
    ),
];

/// The gains of preset `id`, if it is a built-in one.
pub fn preset(id: &str) -> Option<[f32; 10]> {
    PRESETS
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, g)| *g)
}

fn in_range(db: f32) -> bool {
    db.is_finite() && db.abs() <= MAX_DB
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    /// Centre frequency in Hz, one of [`FREQUENCIES`].
    pub frequency: u32,
    /// Gain in dB.
    pub gain: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Equalizer {
    pub enabled: bool,
    /// A [`PRESETS`] id or [`CUSTOM`].
    pub preset: String,
    /// Pre-amplifier in dB.
    pub preamp: f32,
    /// All ten bands, in [`FREQUENCIES`] order.
    pub bands: Vec<Band>,
    /// The last hand-set gains in dB, in [`FREQUENCIES`] order, kept while a built-in preset plays so
    /// that [`CUSTOM`] can be chosen again. Left out of a `PUT`, the stored ones stay.
    #[serde(default)]
    pub custom: Option<Vec<f32>>,
}

impl Default for Equalizer {
    /// What a profile that never saved one has: off and flat.
    fn default() -> Self {
        Self::from_gains(false, "flat", 0.0, [0.0; 10])
    }
}

impl Equalizer {
    pub fn from_gains(enabled: bool, preset: &str, preamp: f32, gains: [f32; 10]) -> Self {
        Self {
            enabled,
            preset: preset.to_owned(),
            preamp,
            bands: FREQUENCIES
                .iter()
                .zip(gains)
                .map(|(&frequency, gain)| Band { frequency, gain })
                .collect(),
            custom: (preset == CUSTOM).then(|| gains.to_vec()),
        }
    }

    /// The hand-set gains to store: the bands themselves when they are the custom ones, else the
    /// kept [`custom`](Self::custom) gains, checked like the bands.
    pub fn custom_gains(&self) -> Result<Option<[f32; 10]>, &'static str> {
        if self.preset == CUSTOM {
            return self.gains().map(Some);
        }
        let Some(custom) = &self.custom else {
            return Ok(None);
        };
        <[f32; 10]>::try_from(custom.as_slice())
            .ok()
            .filter(|gains| gains.iter().copied().all(in_range))
            .map(Some)
            .ok_or("custom must be ten gains between -12 and 12 dB")
    }

    /// The band gains in [`FREQUENCIES`] order, if the value is one a server stores: a known preset,
    /// all ten bands at their frequencies and every level finite and within [`MAX_DB`].
    pub fn gains(&self) -> Result<[f32; 10], &'static str> {
        if self.preset != CUSTOM && preset(&self.preset).is_none() {
            return Err("preset must be custom or a built-in preset");
        }
        if !in_range(self.preamp) {
            return Err("preamp must be between -12 and 12 dB");
        }
        if self.bands.len() != FREQUENCIES.len()
            || self
                .bands
                .iter()
                .zip(FREQUENCIES)
                .any(|(b, f)| b.frequency != f)
        {
            return Err("bands must be the ten bands 31 Hz to 16 kHz, in order");
        }
        let mut gains = [0.0; 10];
        for (slot, band) in gains.iter_mut().zip(&self.bands) {
            if !in_range(band.gain) {
                return Err("every band gain must be between -12 and 12 dB");
            }
            *slot = band.gain;
        }
        Ok(gains)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_is_off_and_flat_with_every_band() {
        let eq = Equalizer::default();
        assert!(!eq.enabled);
        assert_eq!(eq.gains(), Ok([0.0; 10]));
        let v = serde_json::to_value(&eq).unwrap();
        assert_eq!(v["bands"][0], json!({"frequency": 31, "gain": 0.0}));
        assert_eq!(v["bands"][9]["frequency"], 16000);
        assert_eq!(v["preamp"], 0.0);
    }

    #[test]
    fn every_preset_is_valid() {
        for (id, gains) in PRESETS {
            assert_eq!(
                Equalizer::from_gains(true, id, 0.0, gains).gains(),
                Ok(gains),
                "{id}"
            );
        }
    }

    #[test]
    fn custom_gains_are_the_bands_or_the_kept_ones() {
        let hand = Equalizer::from_gains(true, CUSTOM, 0.0, [2.0; 10]);
        assert_eq!(hand.custom_gains(), Ok(Some([2.0; 10])));
        let mut rock = Equalizer::from_gains(true, "rock", 0.0, preset("rock").unwrap());
        assert_eq!(rock.custom_gains(), Ok(None));
        rock.custom = Some(vec![2.0; 10]);
        assert_eq!(rock.custom_gains(), Ok(Some([2.0; 10])));
        for bad in [vec![2.0; 9], vec![12.5; 10], vec![f32::NAN; 10]] {
            rock.custom = Some(bad);
            assert!(rock.custom_gains().is_err());
        }
    }

    #[test]
    fn refuses_values_a_server_must_not_store() {
        let ok = Equalizer::from_gains(true, CUSTOM, -3.0, [1.0; 10]);
        assert!(ok.gains().is_ok());
        let mut e = ok.clone();
        e.preset = "metal".into();
        assert!(e.gains().is_err());
        let mut e = ok.clone();
        e.preamp = 12.5;
        assert!(e.gains().is_err());
        let mut e = ok.clone();
        e.bands[3].gain = -12.1;
        assert!(e.gains().is_err());
        let mut e = ok.clone();
        e.bands[3].gain = f32::NAN;
        assert!(e.gains().is_err());
        let mut e = ok.clone();
        e.bands.pop();
        assert!(e.gains().is_err());
        let mut e = ok.clone();
        e.bands.swap(0, 1);
        assert!(e.gains().is_err());
    }
}
