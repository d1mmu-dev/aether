//! The analysis stage (M4): claim analysis-eligible tracks, capture their stable
//! input via the embedding snapshot store, run the pure DSP and MusiCNN compute
//! functions, publish each group independently, and close the claim as done when
//! every group has reached some conclusion (published, or never attempted).
//! A rejected storage claim (stale `file_generation`) closes the claim as a
//! failure so it is redelivered.
//!
//! The stage is local: it does not depend on the MusicBrainz switch, exactly
//! like [`aether_ident::stages::fingerprint`]. The computation functions live in
//! `aether_ml` and are pure: DSP (`aether_ml::dsp`), MusiCNN
//! (`aether_ml::musicnn::compute`/`aether_ml::musicnn::aggregate`). Publication is
//! done through `aether_ml::analysis_publish`, which fences each group against
//! the worker's exact `file_generation`.

use aether_db::analysis_claim;
use aether_db::stages as db_stages;
use aether_db::stages::{Claim, Stage};
use aether_ml::analysis_publish::{self, AnalysisGroupInputs, AnalysisPublishReport};
use aether_ml::attempt::AnalysisAvailability;
use aether_ml::audio::{self, DecodedAudio};
use aether_ml::musicnn::{self, MusicnnCompute, MusicnnComputeError};
use aether_ml::onnx::{MusiCnnHead, OnnxModel};
use aether_ml::{
    ArtifactError, Capability, CapabilityEvaluationReport, CapabilityStatus, verify_artifact,
};
use aether_net::Failure;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use symphonia::core::formats::probe::Hint;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;

use super::{
    BatchReport, ClaimResult, REDELIVERY_CAP, StageFailure, lost_worker, record_for, run_claims,
};

pub use analysis_claim::AnalysisClaim;

/// Claims taken per batch.
pub const BATCH: i64 = 20;
/// `track_stages.source` of an analysis `done`.
pub const SOURCE: &str = "analysis";
/// A fixed pipeline identity for every group this attempt writes.
pub const PIPELINE_VERSION: &str = "audio-analysis-v1";

/// Run a batch of analysis claims to completion.
pub async fn run_batch(
    ctx: &super::IdentCtx,
    cancel: &CancellationToken,
) -> sqlx::Result<BatchReport> {
    run_batch_until(ctx, cancel, &CancellationToken::new()).await
}

/// [`run_batch`]; once `stop` fires no further claim starts and the ones in
/// flight finish.
pub async fn run_batch_until(
    ctx: &super::IdentCtx,
    cancel: &CancellationToken,
    stop: &CancellationToken,
) -> sqlx::Result<BatchReport> {
    if cancel.is_cancelled() || stop.is_cancelled() {
        return Ok(BatchReport::default());
    }
    // Snapshot setup unusable (missing model directory, unverified artifacts,
    // unopenable store): claim nothing; DSP still runs.
    let workers = ctx.config.analysis.workers;
    let stopper = stop.child_token();
    let availability = analysis_availability(ctx);
    let worker_stop = stopper.clone();
    let mut report =
        run_claims(
            ctx,
            db_stages::claim(
                &ctx.pool,
                Stage::Analysis,
                BATCH,
                super::embedding::audio_runs(ctx),
            )
            .await?,
            workers,
            cancel,
            &stopper,
            move |ctx, claim, cancel| {
                let worker_stop = worker_stop.clone();
                async move {
                    run_claim_stopping(&ctx, &claim, &cancel, &worker_stop, availability).await
                }
            },
        )
        .await?;
    report.halted = stopper.is_cancelled() && !stop.is_cancelled();
    Ok(report)
}

/// Run one claim to its report.
pub async fn run_claim(
    ctx: &super::IdentCtx,
    claim: &Claim,
    cancel: &CancellationToken,
) -> sqlx::Result<ClaimResult> {
    run_claim_stopping(
        ctx,
        claim,
        cancel,
        &CancellationToken::new(),
        analysis_availability(ctx),
    )
    .await
}

async fn run_claim_stopping(
    ctx: &super::IdentCtx,
    claim: &Claim,
    cancel: &CancellationToken,
    stopper: &CancellationToken,
    availability: AnalysisAvailability,
) -> sqlx::Result<ClaimResult> {
    if claim.redelivered >= REDELIVERY_CAP {
        let rec = lost_worker(claim);
        let accepted = db_stages::report_failure(&ctx.pool, claim, &rec).await?;
        return super::embedding::closed(accepted);
    }

    // Atomically capture the stable input for this worker's exact claim, then keep
    // the analysis claim alive across the blocking compute and the finishing
    // future by sharing a single `Arc`.
    // The ledger claim carries the reported-failure count `record_for` needs for the retry cap.
    let ledger = claim.clone();
    let (path_str, claim) = match analysis_claim::analysis_input_for_worker(
        &ctx.pool,
        claim.track_id,
        claim.started_at,
    )
    .await?
    {
        Some((path, claim)) => (path, claim),
        None => return Ok(ClaimResult::Stale),
    };
    let claim = Arc::new(claim);
    let root = ctx.library.root.get();
    let path: PathBuf = path_str.into();
    let ctx_blocking = ctx.clone();
    let permits = ctx
        .analysis_runtime
        .workers
        .get_or_init(|| {
            Arc::new(tokio::sync::Semaphore::new(
                ctx.config.analysis.workers.max(1),
            ))
        })
        .clone();
    let claim_for_compute = Arc::clone(&claim);
    let claim_for_finish = Arc::clone(&claim);
    let outcome = super::embedding::compute_then_finish(
        cancel,
        permits,
        move || {
            compute_and_publish(
                &ctx_blocking,
                claim_for_compute.as_ref(),
                availability,
                &root,
                path.as_path(),
            )
        },
        |outcome| async move {
            // A broken snapshot setup fails every further claim the same way: stop the phase.
            if let Err(f) = &outcome
                && super::embedding::halts_batch(f)
            {
                stopper.cancel();
            }
            finish_outcome(ctx, &ledger, claim_for_finish.as_ref(), outcome).await
        },
    )
    .await;

    match outcome {
        Ok(Some(result)) => result,
        Ok(None) => Ok(ClaimResult::Abandoned),
        Err(join_err) if join_err.is_panic() => std::panic::resume_unwind(join_err.into_panic()),
        Err(_) => Ok(ClaimResult::Abandoned),
    }
}

/// The blocking compute+publish for one claim. Returns a report when the attempt
/// is resolved; otherwise returns a failure (storage rejection, snapshot or
/// decode error).
fn compute_and_publish(
    ctx: &super::IdentCtx,
    claim: &AnalysisClaim,
    availability: AnalysisAvailability,
    root: &Path,
    path: &Path,
) -> Result<AnalysisPublishReport, StageFailure> {
    // The embedding stage decoded this file version already and handed its DSP readings over
    // (`publish_dsp`): nothing to read. MusiCNN still needs the audio here.
    if !availability.musicnn
        && tokio::runtime::Handle::current()
            .block_on(aether_db::analysis::dsp_present(
                &ctx.pool,
                claim.track_id,
                claim.file_generation,
                PIPELINE_VERSION,
            ))
            .unwrap_or(false)
    {
        return Ok(AnalysisPublishReport::default());
    }

    // ---- stable input ----------------------------------------------------
    let store = match super::embedding::snapshot_store(ctx) {
        Ok(s) => s,
        Err(e) => {
            return Err(StageFailure::Infrastructure(Failure::new(
                "SNAPSHOT_UNAVAILABLE",
                format!("snapshot open: {e}"),
            )));
        }
    };
    // Shares the embedding stage's store and slots: wait for a slot rather than fail.
    let src = store
        .create_waiting(root, path, super::embedding::SNAPSHOT_SLOT_WAIT)
        .map_err(|e| snapshot_create_failure(&e))?;
    let open = || -> Result<Box<dyn symphonia::core::io::MediaSource>, StageFailure> {
        Ok(Box::new(src.open().map_err(|e| {
            StageFailure::Infrastructure(Failure::new(
                "SNAPSHOT_UNAVAILABLE",
                format!("snapshot reopen: {e}"),
            ))
        })?))
    };
    // DSP only (MusiCNN runs here): a listed ML server decodes the whole file and answers the
    // readings, so this machine only reads it.
    let remote = if availability.dsp && !availability.musicnn {
        let ml = &ctx.embedding_runtime.remote_ml;
        super::embedding::upload_bytes(ml, &src)
            .and_then(|(file, _lease)| {
                ml.file_blocking(&file, super::embedding::path_extension(path).as_deref())
            })
            .map(|(_, dsp)| dsp)
    } else {
        None
    };
    let audio = match remote {
        Some(_) => None,
        None => Some(
            decode_and_resample_media_source(open()?, &hint_for(path))
                .map_err(audio_error_to_stage_failure)?,
        ),
    };

    // ---- capabilities ----------------------------------------------------
    let mut inputs = AnalysisGroupInputs::default();

    // DSP: always available; a failing group is simply omitted (not a failure).
    // The readings are owned here for the duration of `compute_and_publish` so the
    // `AnalysisGroupInputs` borrows remain valid for the `block_on` below.
    let dsp = match (remote, &audio) {
        (Some(answer), _) => answer,
        (None, Some(audio)) if availability.dsp => {
            aether_ml::remote::DspAnswer::of(&audio.mono_16k)
        }
        _ => aether_ml::remote::DspAnswer::default(),
    };
    if let Some(ref l) = dsp.loudness {
        inputs.loudness = Some((PIPELINE_VERSION, l));
    }
    if let Some(ref k) = dsp.key {
        inputs.key = Some((PIPELINE_VERSION, k));
    }
    if let Some(ref t) = dsp.tempo {
        inputs.tempo = Some((PIPELINE_VERSION, t));
    }

    // MusiCNN: only when the verified model directory is configured. The runtime is
    // initialized once per process and cached on `ctx.analysis_runtime` (mirroring
    // `stages::embedding::runtime_now`), never reloaded per track.
    let mut musicnn_agg: Option<musicnn::MusicnnAggregate> = None;
    // With MusiCNN the audio is always decoded here (the ML server path is DSP only).
    if let (true, Some(audio)) = (availability.musicnn, &audio) {
        let runtime = match runtime_now(ctx) {
            Ok(r) => r,
            Err(_) => {
                return Err(StageFailure::Transient(Failure {
                    code: "MUSICANN_UNAVAILABLE".to_owned(),
                    message: "failed to load MusiCNN models".to_owned(),
                }));
            }
        };
        if let Ok(comp) = runtime.compute(&audio.mono_16k)
            && let musicnn::MusicnnAnalysisResult::Aggregate(a) = musicnn::aggregate(&comp)
        {
            musicnn_agg = Some(a);
        }
        if let Some(ref agg) = musicnn_agg {
            inputs.musicnn = Some((PIPELINE_VERSION, agg));
        }
    }

    // ---- publish ----------------------------------------------------------
    let report = analysis_publish::publish_track_analysis_blocking(
        &tokio::runtime::Handle::current(),
        &ctx.pool,
        claim.track_id,
        claim.file_generation,
        &inputs,
    );

    // ---- evaluate completion (D-157) -------------------------------------
    if aether_ml::attempt::analysis_groups_resolved([
        report.musicnn.as_ref(),
        report.loudness.as_ref(),
        report.key.as_ref(),
        report.tempo.as_ref(),
    ]) {
        Ok(report)
    } else {
        Err(StageFailure::Transient(Failure::new(
            "ANALYSIS_STORAGE_REJECTED",
            "analysis group write rejected: stale or deleted file generation",
        )))
    }
}

/// Stores DSP readings another stage computed from the same file version (fenced by
/// `file_generation`). A failure only means the analysis stage computes them itself.
pub(crate) async fn publish_dsp(
    pool: &sqlx::PgPool,
    track: uuid::Uuid,
    file_generation: i64,
    dsp: &aether_ml::remote::DspAnswer,
) {
    let inputs = AnalysisGroupInputs {
        loudness: dsp.loudness.as_ref().map(|l| (PIPELINE_VERSION, l)),
        key: dsp.key.as_ref().map(|k| (PIPELINE_VERSION, k)),
        tempo: dsp.tempo.as_ref().map(|t| (PIPELINE_VERSION, t)),
        musicnn: None,
    };
    aether_ml::analysis_publish::publish_track_analysis(pool, track, file_generation, &inputs)
        .await;
}

/// Decode an already-open MediaSource into a mono 16 kHz tail, mirroring the
/// embedder's snapshot/decode contract.
fn decode_and_resample_media_source(
    source: Box<dyn symphonia::core::io::MediaSource>,
    hint: &Hint,
) -> Result<DecodedAudio, audio::AudioError> {
    audio::decode_and_resample_media_source(source, hint)
}

/// Decode hint derived from the track path.
fn hint_for(path: &Path) -> Hint {
    let mut h = Hint::new();
    if let Some(ext) = path.extension().map(|e| e.to_string_lossy().to_lowercase()) {
        h.with_extension(&ext);
    }
    h
}

/// Populate the analysis availability: `musicnn` is `true` only when the cached
/// runtime (initialized once per process, see [`runtime_now`]) loaded successfully;
/// `dsp` is always `true`.
fn analysis_availability(ctx: &super::IdentCtx) -> AnalysisAvailability {
    AnalysisAvailability {
        musicnn: runtime_now(ctx).is_ok(),
        dsp: true,
    }
}

/// Initialize once, retaining success or failure until the process restarts,
/// exactly like [`super::embedding::runtime_now`]: the pinned MusiCNN models are
/// loaded and verified a single time per process, not once per claimed track.
fn runtime_now(ctx: &super::IdentCtx) -> Result<Arc<AnalysisRuntime>, CapabilityEvaluationReport> {
    let mut slot = ctx
        .analysis_runtime
        .runtime
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(result) = slot.as_ref() {
        return result.clone();
    }
    let result = initialize_musicnn(&ctx.config.analysis);
    *slot = Some(result.clone());
    result
}

/// An unset `AETHER_MUSICNN_MODEL_DIR` with `DISABLE_MUSICNN=false` is a provisioning
/// error, not an operator opt-out: the required core artifact is reported missing.
fn musicnn_unconfigured_status() -> CapabilityEvaluationReport {
    CapabilityEvaluationReport {
        capabilities: [(
            Capability::MusicnnAnalysis,
            CapabilityStatus::Unavailable {
                errors: vec![aether_ml::ArtifactFailure {
                    artifact_id: OnnxModel::MusiCnnCore.artifact_id(),
                    category: aether_ml::FailureCategory::Missing,
                    message: "AETHER_MUSICNN_MODEL_DIR is not configured".into(),
                }],
            },
        )]
        .into(),
    }
}

fn musicnn_disabled_status() -> CapabilityEvaluationReport {
    CapabilityEvaluationReport {
        capabilities: [(
            Capability::MusicnnAnalysis,
            CapabilityStatus::Disabled {
                reason: "DISABLE_MUSICNN is active".into(),
            },
        )]
        .into(),
    }
}

/// Resolve the analysis config into a loaded runtime, or the reason it is
/// unavailable. Called at most once per process by [`runtime_now`].
fn initialize_musicnn(
    config: &crate::AnalysisConfig,
) -> Result<Arc<AnalysisRuntime>, CapabilityEvaluationReport> {
    if config.disabled {
        return Err(musicnn_disabled_status());
    }
    let Some(model_dir) = config.model_dir.as_deref() else {
        return Err(musicnn_unconfigured_status());
    };
    load_musicnn_compute(model_dir).map(|compute| {
        Arc::new(AnalysisRuntime {
            compute: Mutex::new(compute),
        })
    })
}

/// Build an unavailable capability report for a single artifact verification
/// failure.
fn capability_eval_unavailable(cap: Capability, e: ArtifactError) -> CapabilityEvaluationReport {
    CapabilityEvaluationReport {
        capabilities: [(
            cap,
            CapabilityStatus::Unavailable {
                errors: vec![e.into()],
            },
        )]
        .into(),
    }
}

/// Load the MusiCNN compute from the certified model directory. Fails closed
/// when any of the pinned artifacts cannot be verified.
fn load_musicnn_compute(model_dir: &Path) -> Result<MusicnnCompute, CapabilityEvaluationReport> {
    // Each artifact is read and hashed once, here (the first failing one is reported).
    let core = verify_artifact(model_dir, &OnnxModel::MusiCnnCore.descriptor())
        .map_err(|e| capability_eval_unavailable(Capability::MusicnnAnalysis, e))?;
    let heads: std::collections::BTreeMap<aether_ml::onnx::MusiCnnHead, aether_ml::VerifiedBytes> =
        MusiCnnHead::all()
            .iter()
            .map(|&head| {
                let descriptor = head.descriptor();
                let vb = verify_artifact(model_dir, &descriptor)
                    .map_err(|e| capability_eval_unavailable(Capability::MusicnnAnalysis, e))?;
                Ok((head, vb))
            })
            .collect::<Result<_, CapabilityEvaluationReport>>()?;
    MusicnnCompute::from_verified_artifacts(&core, &heads)
        .map_err(|e| capability_compute_unavailable(Capability::MusicnnAnalysis, e))
}

/// Build an unavailable capability report for a MusiCNN compute construction
/// failure (e.g. `OnnxError` from a corrupted model artifact).
fn capability_compute_unavailable(
    cap: Capability,
    e: MusicnnComputeError,
) -> CapabilityEvaluationReport {
    let message = e.to_string();
    CapabilityEvaluationReport {
        capabilities: [(
            cap,
            CapabilityStatus::Unavailable {
                errors: vec![aether_ml::ArtifactFailure {
                    artifact_id: OnnxModel::MusiCnnCore.artifact_id(),
                    category: aether_ml::FailureCategory::ConsumerLoadFailed,
                    message,
                }],
            },
        )]
        .into(),
    }
}

/// Convert an audio decode error into the stage's failure type. The caller
/// captures the decode failure before the `?` is applied.
/// A failed snapshot: one bad file fails that file only, as in the embedding stage.
fn snapshot_create_failure(e: &aether_ml::input_snapshot::SnapshotError) -> StageFailure {
    super::embedding::snapshot_failure(e)
}

fn audio_error_to_stage_failure(e: audio::AudioError) -> StageFailure {
    match e {
        // Truncated or unreadable file content: a bounded retry of this file, like embedding.
        audio::AudioError::Io(err) => {
            StageFailure::Transient(Failure::new("DECODE_IO", err.to_string()))
        }
        audio::AudioError::UnsupportedFormat(msg) => {
            StageFailure::Unreadable(Failure::new("UNSUPPORTED_FORMAT", msg))
        }
        audio::AudioError::CorruptAudio(msg) => {
            StageFailure::Unreadable(Failure::new("CORRUPT_AUDIO", msg))
        }
        audio::AudioError::NoAudioTrack => {
            StageFailure::Unreadable(Failure::new("NO_AUDIO_TRACK", "no audio track found"))
        }
        audio::AudioError::EmptyAudio => StageFailure::Unreadable(Failure::new(
            "EMPTY_AUDIO",
            "audio stream contains no samples",
        )),
        audio::AudioError::UnsupportedSampleRate(rate) => StageFailure::Unreadable(Failure::new(
            "UNSUPPORTED_SAMPLE_RATE",
            format!("{rate} Hz"),
        )),
        audio::AudioError::UnsupportedChannels(ch) => StageFailure::Unreadable(Failure::new(
            "UNSUPPORTED_CHANNELS",
            format!("{ch} channels"),
        )),
        audio::AudioError::Resample(msg) => {
            StageFailure::Transient(Failure::new("RESAMPLE_ERROR", msg))
        }
        audio::AudioError::BufferOverflow => StageFailure::Transient(Failure::new(
            "BUFFER_OVERFLOW",
            "audio exceeds allocation bounds",
        )),
        audio::AudioError::FrameCountMismatch { expected, actual } => {
            StageFailure::Transient(Failure::new(
                "FRAME_COUNT_MISMATCH",
                format!("{expected} frames expected, {actual} decoded"),
            ))
        }
        audio::AudioError::DecodedIdentityMismatch => StageFailure::Transient(Failure::new(
            "DECODED_IDENTITY_MISMATCH",
            "decoded audio changed between passes",
        )),
        audio::AudioError::TimedOut(limit) => StageFailure::Unreadable(Failure::new(
            "DECODE_TIMEOUT",
            format!("decoding took longer than {} s", limit.as_secs()),
        )),
    }
}

/// Build the evidence JSON used when a claim is reported done.
fn evidence(loudness: bool, key: bool, tempo: bool, musicnn: bool) -> Value {
    json!({
        "groups": {
            "loudness": loudness,
            "key": key,
            "tempo": tempo,
            "musicnn": musicnn,
        }
    })
}

/// A loaded MusiCNN compute, cached on [`IdentCtx`] alongside [`EmbeddingRuntime`].
/// Wrapped in a [`Mutex`] because [`MusicnnCompute::compute`] takes `&mut self` (the
/// mel frontend reuses scratch buffers) while the underlying ONNX session pools are
/// fixed at size 1 regardless of [`crate::AnalysisConfig::workers`]: the workers decode and
/// run the DSP in parallel, and take turns on the MusiCNN inference.
pub struct AnalysisRuntime {
    compute: Mutex<MusicnnCompute>,
}

impl AnalysisRuntime {
    fn compute(
        &self,
        tail_mono_16k: &[f32],
    ) -> Result<musicnn::MusicnnComputation, MusicnnComputeError> {
        self.compute
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .compute(tail_mono_16k)
    }
}

/// Finalise a claim's outcome. `ledger` is the stage claim as taken (its `attempts` decide whether a failure is
/// retried or terminal, `RETRY_CAP`); `claim` the worker's fenced snapshot of it.
async fn finish_outcome(
    ctx: &super::IdentCtx,
    ledger: &Claim,
    claim: &AnalysisClaim,
    outcome: Result<AnalysisPublishReport, StageFailure>,
) -> sqlx::Result<ClaimResult> {
    let ledger = Claim {
        track_id: claim.track_id,
        stage: Stage::Analysis,
        started_at: claim.started_at,
        ..ledger.clone()
    };
    match outcome {
        Ok(report) => {
            let evidence = evidence(
                report.loudness.is_some(),
                report.key.is_some(),
                report.tempo.is_some(),
                report.musicnn.is_some(),
            );
            let mut conn = ctx.pool.acquire().await?;
            let done = db_stages::report_done(&mut conn, &ledger, SOURCE, &evidence).await?;
            Ok(if done {
                ClaimResult::Done
            } else {
                ClaimResult::Stale
            })
        }
        // Every snapshot slot stayed taken: give the claim back (due now, no attempt).
        Err(StageFailure::Infrastructure(f)) if f.code == super::embedding::SNAPSHOT_BUSY => {
            db_stages::release(&ctx.pool, std::slice::from_ref(&ledger)).await?;
            Ok(ClaimResult::Stale)
        }
        Err(failure) => {
            let record = record_for(&ledger, &failure, OffsetDateTime::now_utc());
            let accepted = db_stages::report_failure(&ctx.pool, &ledger, &record).await?;
            super::embedding::closed(accepted)
        }
    }
}

#[cfg(test)]
mod tests {
    use aether_ml::attempt::analysis_groups_resolved;

    /// One bad file (a symlink, no read permission, too big, gone) fails that file only; only
    /// a broken snapshot setup stops the phase.
    #[test]
    fn a_bad_file_does_not_block_the_library() {
        use super::super::embedding::halts_batch;
        use aether_ml::input_snapshot::{SnapshotClass as C, SnapshotError};
        let fail = |class| {
            super::snapshot_create_failure(&SnapshotError::new(class, std::io::Error::other("x")))
        };
        for class in [
            C::Missing,
            C::TooLarge,
            C::NotRegular,
            C::InvalidPath,
            C::Unreadable,
        ] {
            let f = fail(class);
            assert!(!halts_batch(&f), "{class:?}: {f:?}");
            assert!(
                !matches!(f, super::StageFailure::Infrastructure(_)),
                "{class:?}: {f:?}"
            );
        }
        assert!(halts_batch(&fail(C::Infrastructure)));
        assert!(!halts_batch(&fail(C::Busy)), "backpressure");
    }

    /// Symphonia reports a truncated WAV or OGG as an I/O error: that file is retried a
    /// bounded number of times, as in the embedding stage, not forever.
    #[test]
    fn a_truncated_file_is_a_bounded_retry() {
        let f = super::audio_error_to_stage_failure(aether_ml::audio::AudioError::Io(
            std::io::Error::from(std::io::ErrorKind::UnexpectedEof),
        ));
        assert!(matches!(f, super::StageFailure::Transient(_)), "{f:?}");
    }

    #[test]
    fn groups_resolved_accepts_absent_and_published_groups() {
        // No group attempted is vacuously resolved; one rejected group is not.
        assert!(analysis_groups_resolved::<()>([None, None, None, None]));
        let ok = Some(Ok(()));
        let err = Some(Err(()));
        assert!(analysis_groups_resolved([ok.as_ref(), None, None, None]));
        assert!(!analysis_groups_resolved([
            ok.as_ref(),
            ok.as_ref(),
            ok.as_ref(),
            err.as_ref()
        ]));
    }
}
