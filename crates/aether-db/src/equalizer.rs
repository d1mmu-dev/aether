//! Per-profile graphic equalizer (D-418), `profile_equalizer`.

use aether_api_types::equalizer::Equalizer;
use aether_core::profile::ProfileId;
use sqlx::PgPool;

/// The profile's equalizer, or the default (off and flat) when it never saved one.
pub async fn get(pool: &PgPool, profile: ProfileId) -> sqlx::Result<Equalizer> {
    let row: Option<(bool, String, f32, Vec<f32>)> = sqlx::query_as(
        "SELECT enabled, preset, preamp_db, gains_db FROM profile_equalizer WHERE profile_id = $1",
    )
    .bind(profile.into_uuid())
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some((enabled, preset, preamp, gains)) => {
            let mut eq = Equalizer::from_gains(enabled, &preset, preamp, [0.0; 10]);
            for (band, gain) in eq.bands.iter_mut().zip(gains) {
                band.gain = gain;
            }
            eq
        }
        None => Equalizer::default(),
    })
}

/// Stores the profile's equalizer; `gains` are the checked band gains of `eq`.
pub async fn put(
    pool: &PgPool,
    profile: ProfileId,
    eq: &Equalizer,
    gains: [f32; 10],
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO profile_equalizer (profile_id, enabled, preset, preamp_db, gains_db)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (profile_id) DO UPDATE SET
             enabled = EXCLUDED.enabled, preset = EXCLUDED.preset,
             preamp_db = EXCLUDED.preamp_db, gains_db = EXCLUDED.gains_db, updated_at = now()",
    )
    .bind(profile.into_uuid())
    .bind(eq.enabled)
    .bind(&eq.preset)
    .bind(eq.preamp)
    .bind(gains.to_vec())
    .execute(pool)
    .await?;
    Ok(())
}
