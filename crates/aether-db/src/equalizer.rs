//! Per-profile graphic equalizer (D-418), `profile_equalizer`.

use aether_api_types::equalizer::Equalizer;
use aether_core::profile::ProfileId;
use sqlx::PgPool;

/// `enabled`, `preset`, `preamp_db`, `gains_db`, `custom_gains_db`.
type Row = (bool, String, f32, Vec<f32>, Option<Vec<f32>>);

/// The profile's equalizer, or the default (off and flat) when it never saved one.
pub async fn get(pool: &PgPool, profile: ProfileId) -> sqlx::Result<Equalizer> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT enabled, preset, preamp_db, gains_db, custom_gains_db
         FROM profile_equalizer WHERE profile_id = $1",
    )
    .bind(profile.into_uuid())
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some((enabled, preset, preamp, gains, custom)) => {
            let mut eq = Equalizer::from_gains(enabled, &preset, preamp, [0.0; 10]);
            for (band, gain) in eq.bands.iter_mut().zip(gains) {
                band.gain = gain;
            }
            eq.custom = custom;
            eq
        }
        None => Equalizer::default(),
    })
}

/// Stores the profile's equalizer; `gains` and `custom` are the checked band and hand-set gains of
/// `eq`. Without `custom` the stored hand-set gains stay.
pub async fn put(
    pool: &PgPool,
    profile: ProfileId,
    eq: &Equalizer,
    gains: [f32; 10],
    custom: Option<[f32; 10]>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO profile_equalizer (profile_id, enabled, preset, preamp_db, gains_db, custom_gains_db)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (profile_id) DO UPDATE SET
             enabled = EXCLUDED.enabled, preset = EXCLUDED.preset,
             preamp_db = EXCLUDED.preamp_db, gains_db = EXCLUDED.gains_db,
             custom_gains_db = COALESCE(EXCLUDED.custom_gains_db, profile_equalizer.custom_gains_db),
             updated_at = now()",
    )
    .bind(profile.into_uuid())
    .bind(eq.enabled)
    .bind(&eq.preset)
    .bind(eq.preamp)
    .bind(gains.to_vec())
    .bind(custom.map(|c| c.to_vec()))
    .execute(pool)
    .await?;
    Ok(())
}
