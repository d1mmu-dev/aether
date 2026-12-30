//! The profile's equalizer (D-418): edits on the value and handing it to the browser's audio graph
//! (`window.aether.equalizer` in `bridge.js`).

use aether_api_types::equalizer::{CUSTOM, Equalizer, FREQUENCIES, MAX_DB, preset};

pub const PATH: &str = "/api/settings/equalizer";

/// Applies `eq` to playback at once; `None` (signed out) plays flat.
pub fn apply(eq: Option<&Equalizer>) {
    crate::ui::bridge("equalizer", vec![crate::ui::js(bridge_arg(eq))]);
}

fn bridge_arg(eq: Option<&Equalizer>) -> String {
    eq.and_then(|e| serde_json::to_string(e).ok())
        .unwrap_or_default()
}

/// `31 Hz`, `1 kHz`, `16 kHz`.
pub fn label(frequency: u32) -> String {
    if frequency >= 1000 {
        format!("{} kHz", frequency / 1000)
    } else {
        format!("{frequency} Hz")
    }
}

/// `31`, `1k`, `16k`: [`label`] for narrow screens.
pub fn label_short(frequency: u32) -> String {
    if frequency >= 1000 {
        format!("{}k", frequency / 1000)
    } else {
        frequency.to_string()
    }
}

/// `+3.5`, `0`, `-12`: [`db`] without the unit, for narrow screens.
pub fn db_short(value: f32) -> String {
    if value > 0.0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

/// `+3.5 dB`, `0 dB`, `-12 dB`.
pub fn db(value: f32) -> String {
    if value > 0.0 {
        format!("+{value} dB")
    } else {
        format!("{value} dB")
    }
}

/// A slider's text as a level: within the allowed range, on a 0.5 dB step.
pub fn parse_db(text: &str) -> Option<f32> {
    let v: f32 = text.trim().parse().ok().filter(|v: &f32| v.is_finite())?;
    Some(((v * 2.0).round() / 2.0).clamp(-MAX_DB, MAX_DB))
}

/// `eq` with band `index` at `gain`: hand-set gains are the custom preset, and the ones kept for it.
pub fn with_gain(eq: &Equalizer, index: usize, gain: f32) -> Equalizer {
    let mut next = eq.clone();
    if let Some(band) = next.bands.get_mut(index) {
        band.gain = gain;
        next.preset = CUSTOM.into();
        next.custom = Some(next.bands.iter().map(|b| b.gain).collect());
    }
    next
}

/// `eq` with the gains of preset `id`: a built-in one, or the kept hand-set gains for the custom one.
/// Anything else, or custom with none kept, leaves it as it is.
pub fn with_preset(eq: &Equalizer, id: &str) -> Equalizer {
    let gains = if id == CUSTOM {
        eq.custom_gains().ok().flatten()
    } else {
        preset(id)
    };
    match gains {
        Some(gains) => Equalizer {
            custom: eq.custom.clone(),
            ..Equalizer::from_gains(eq.enabled, id, eq.preamp, gains)
        },
        None => eq.clone(),
    }
}

/// `eq` flat and without pre-amplification, still on or off as it was. Hand-set gains stay kept.
pub fn reset(eq: &Equalizer) -> Equalizer {
    Equalizer {
        custom: eq.custom.clone(),
        ..Equalizer::from_gains(eq.enabled, "flat", 0.0, [0.0; FREQUENCIES.len()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_levels() {
        let labels: Vec<String> = FREQUENCIES.iter().map(|&f| label(f)).collect();
        assert_eq!(labels[0], "31 Hz");
        assert_eq!(labels[4], "500 Hz");
        assert_eq!(labels[5], "1 kHz");
        assert_eq!(labels[9], "16 kHz");
        assert_eq!(db(3.5), "+3.5 dB");
        assert_eq!(db(0.0), "0 dB");
        assert_eq!(db(-12.0), "-12 dB");
        assert_eq!(label_short(31), "31");
        assert_eq!(label_short(16000), "16k");
        assert_eq!(db_short(3.5), "+3.5");
        assert_eq!(db_short(-1.0), "-1");
    }

    #[test]
    fn slider_text_is_stepped_and_clamped() {
        assert_eq!(parse_db("3.3"), Some(3.5));
        assert_eq!(parse_db("-0.2"), Some(0.0));
        assert_eq!(parse_db("40"), Some(12.0));
        assert_eq!(parse_db("-40"), Some(-12.0));
        assert_eq!(parse_db("NaN"), None);
        assert_eq!(parse_db("loud"), None);
    }

    #[test]
    fn edits_keep_every_band_valid() {
        let on = Equalizer {
            enabled: true,
            ..Equalizer::default()
        };
        let rock = with_preset(&on, "rock");
        assert_eq!(rock.preset, "rock");
        assert!(rock.enabled);
        assert_eq!(rock.gains(), Ok(preset("rock").unwrap()));
        assert_eq!(with_preset(&rock, "metal"), rock);

        let moved = with_gain(&rock, 2, -6.0);
        assert_eq!(moved.preset, CUSTOM);
        assert_eq!(moved.bands[2].gain, -6.0);
        assert!(moved.gains().is_ok());
        assert_eq!(with_gain(&rock, 10, 1.0), rock, "no such band");

        let mut loud = moved.clone();
        loud.preamp = -6.0;
        let flat = reset(&loud);
        assert!(flat.enabled);
        assert_eq!(flat.preamp, 0.0);
        assert_eq!(flat.gains(), Ok([0.0; 10]));
    }

    #[test]
    fn hand_set_gains_come_back_after_a_preset() {
        let on = Equalizer {
            enabled: true,
            ..Equalizer::default()
        };
        assert_eq!(with_preset(&on, CUSTOM), on, "none set yet");

        let mine = with_gain(&with_gain(&on, 0, 5.0), 9, -3.0);
        let rock = with_preset(&mine, "rock");
        assert_eq!(rock.gains(), Ok(preset("rock").unwrap()));
        assert_eq!(with_preset(&rock, CUSTOM), mine);
        assert_eq!(with_preset(&reset(&rock), CUSTOM), mine);
    }

    #[test]
    fn signed_out_hands_the_bridge_nothing() {
        assert_eq!(bridge_arg(None), "");
        let json = bridge_arg(Some(&Equalizer::default()));
        let back: Equalizer = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Equalizer::default());
    }
}
