//! Real queue/DB + real local files; no slskd or peer network.
use aether_core::profile::ProfileId;
use aether_db::{
    PgPool,
    slskd_downloads::{self as dl, CreateOutcome, DestRel, NewDownload},
};
use aether_jobs::queue;
use aether_library::{
    ingest::RelPath,
    slskd::{
        self,
        publication::{self, Outcome, Roots},
    },
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

async fn ready(pool: &PgPool) -> (Uuid, dl::Fence) {
    ready_at(pool, "Artist/Album/track.flac").await
}
async fn ready_at(pool: &PgPool, destination: &str) -> (Uuid, dl::Fence) {
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO users(id,username,password_hash) VALUES($1,'publisher','x')")
        .bind(user)
        .execute(pool)
        .await
        .unwrap();
    let profile: Uuid =
        sqlx::query_scalar("SELECT id FROM profiles WHERE user_id=$1 AND kind='main'")
            .bind(user)
            .fetch_one(pool)
            .await
            .unwrap();
    let new = NewDownload::new(
        ProfileId::new(profile),
        "http://slskd.lan:5030",
        0,
        "peer",
        "remote\\track.flac",
        1000,
        1000,
        DestRel::parse(destination).unwrap(),
    )
    .unwrap();
    let CreateOutcome::Created(id) = slskd::enqueue(pool, &new).await.unwrap() else {
        panic!()
    };
    let job = queue::claim(pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    let fence = dl::claim_for_job(pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    assert!(dl::mark_enqueue_sent(pool, fence).await.unwrap());
    assert!(
        dl::mark_remote_active(pool, fence, Uuid::new_v4())
            .await
            .unwrap()
    );
    assert!(dl::mark_remote_succeeded(pool, fence).await.unwrap());
    (id, fence)
}
fn roots() -> (tempfile::TempDir, Roots) {
    let dir = tempfile::tempdir().unwrap();
    let roots = Roots {
        completed: dir.path().join("completed"),
        music: dir.path().join("music"),
    };
    std::fs::create_dir(&roots.completed).unwrap();
    std::fs::create_dir(&roots.music).unwrap();
    std::fs::write(roots.completed.join("ready.flac"), vec![7; 1000]).unwrap();
    (dir, roots)
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn publication_permission_tracks_state_lease_and_cancellation(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    assert!(!dl::publication_allowed(&pool, fence).await.unwrap());
    assert!(dl::begin_publish(&pool, fence).await.unwrap());
    assert!(dl::publication_allowed(&pool, fence).await.unwrap());
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=(SELECT job_id FROM slskd_downloads WHERE id=$1)")
        .bind(id).execute(&pool).await.unwrap();
    assert!(!dl::publication_allowed(&pool, fence).await.unwrap());
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()+interval '1 minute' WHERE id=(SELECT job_id FROM slskd_downloads WHERE id=$1)")
        .bind(id).execute(&pool).await.unwrap();
    let profile = dl::load(&pool, id).await.unwrap().unwrap().profile.unwrap();
    dl::request_cancel(&pool, profile, id).await.unwrap();
    assert!(!dl::publication_allowed(&pool, fence).await.unwrap());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn second_call_cannot_settle_an_inflight_publication(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    assert!(dl::begin_publish(&pool, fence).await.unwrap());
    let profile = dl::load(&pool, id).await.unwrap().unwrap().profile.unwrap();
    dl::request_cancel(&pool, profile, id).await.unwrap();
    let (_dir, roots) = roots();
    let got = publication::publish(
        &pool,
        fence,
        roots,
        RelPath::parse("ready.flac").unwrap(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(got, Outcome::Skipped);
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Publishing
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn publishes_real_file_records_receipt_and_queues_scan(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    let (_dir, roots) = roots();
    let dest = roots.music.join("Artist/Album/track.flac");
    let got = publication::publish(
        &pool,
        fence,
        roots,
        RelPath::parse("ready.flac").unwrap(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(got, Outcome::Published);
    assert_eq!(std::fs::read(dest).unwrap(), vec![7; 1000]);
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Published);
    assert_eq!(row.receipt.unwrap().bytes, 1000);
    let scans = queue::claim(&pool, "library", 10, Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(scans.len(), 1);
    assert_eq!(
        scans[0].payload,
        serde_json::json!({"kind":"path","path":"Artist/Album/track.flac"})
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn cancellation_before_publication_settles_without_file_or_scan(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    let profile = dl::load(&pool, id).await.unwrap().unwrap().profile.unwrap();
    dl::request_cancel(&pool, profile, id).await.unwrap();
    let (_dir, roots) = roots();
    let dest = roots.music.join("Artist/Album/track.flac");
    let got = publication::publish(
        &pool,
        fence,
        roots,
        RelPath::parse("ready.flac").unwrap(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(got, Outcome::Cancelled);
    assert!(!dest.exists());
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Cancelled
    );
    assert!(
        queue::claim(&pool, "library", 1, Duration::from_secs(60))
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn scanner_failure_keeps_published_file_and_requires_reconciliation(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    sqlx::raw_sql("CREATE FUNCTION reject_scan() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'test scanner rejection'; END $$;
        CREATE TRIGGER reject_scan BEFORE INSERT ON jobs FOR EACH ROW WHEN(NEW.queue='library') EXECUTE FUNCTION reject_scan();")
        .execute(&pool).await.unwrap();
    let (_dir, roots) = roots();
    let dest = roots.music.join("Artist/Album/track.flac");
    assert!(
        publication::publish(
            &pool,
            fence,
            roots,
            RelPath::parse("ready.flac").unwrap(),
            &CancellationToken::new()
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(dest).unwrap(), vec![7; 1000]);
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Publishing
    );
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=(SELECT job_id FROM slskd_downloads WHERE id=$1)")
        .bind(id).execute(&pool).await.unwrap();
    let job = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        dl::claim_for_job(&pool, id, job.id, job.attempts)
            .await
            .unwrap()
            .unwrap()
            .state,
        dl::State::NeedsReconcile
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn invalid_filesystem_destination_is_failed_not_left_active(pool: PgPool) {
    let (id, fence) = ready_at(&pool, "Artist/C:/track.flac").await;
    let (_dir, roots) = roots();
    let got = publication::publish(
        &pool,
        fence,
        roots,
        RelPath::parse("ready.flac").unwrap(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(got, Outcome::Failed(dl::FailureReason::IngestFailed));
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Failed
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn shutdown_before_start_preserves_retryable_request(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    let (_dir, roots) = roots();
    let dest = roots.music.join("Artist/Album/track.flac");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = publication::publish(
        &pool,
        fence,
        roots,
        RelPath::parse("ready.flac").unwrap(),
        &cancel,
    )
    .await;
    assert!(matches!(
        result,
        Err(aether_jobs::worker::JobError::Retry(_))
    ));
    assert!(!dest.exists());
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::RemoteSucceeded
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn shutdown_during_begin_waits_for_copy_and_keeps_destination_absent(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    // Hold the publication transition before spawn_blocking, without timing-based sleeps.
    let mut lock = pool.acquire().await.unwrap().detach();
    sqlx::query("SELECT pg_advisory_lock(7401, 1)")
        .execute(&mut lock)
        .await
        .unwrap();
    sqlx::raw_sql("CREATE FUNCTION block_begin() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_advisory_xact_lock(7401,1); RETURN NEW; END $$;
        CREATE TRIGGER block_begin BEFORE UPDATE ON slskd_downloads FOR EACH ROW WHEN(NEW.state='publishing' AND OLD.state='remote_succeeded') EXECUTE FUNCTION block_begin();")
        .execute(&pool).await.unwrap();
    let (_dir, roots) = roots();
    let dest = roots.music.join("Artist/Album/track.flac");
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let worker_pool = pool.clone();
    let worker = tokio::spawn(async move {
        publication::publish(
            &worker_pool,
            fence,
            roots,
            RelPath::parse("ready.flac").unwrap(),
            &token,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory' AND classid=7401 AND objid=1 AND NOT granted AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))")
                .fetch_one(&pool).await.unwrap();
            if waiting { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap();
    cancel.cancel();
    sqlx::query("SELECT pg_advisory_unlock(7401,1)")
        .execute(&mut lock)
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(got, Outcome::NeedsReconcile);
    assert!(!dest.exists());
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::NeedsReconcile
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn existing_destination_is_preserved_and_recorded_as_failure(pool: PgPool) {
    let (id, fence) = ready(&pool).await;
    let (_dir, roots) = roots();
    let dest = roots.music.join("Artist/Album/track.flac");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(&dest, b"existing music").unwrap();
    let got = publication::publish(
        &pool,
        fence,
        roots,
        RelPath::parse("ready.flac").unwrap(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(got, Outcome::Failed(dl::FailureReason::DestinationExists));
    assert_eq!(std::fs::read(dest).unwrap(), b"existing music");
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Failed);
    assert_eq!(row.failure_reason.as_deref(), Some("destination_exists"));
    assert!(
        queue::claim(&pool, "library", 1, Duration::from_secs(60))
            .await
            .unwrap()
            .is_empty()
    );
}
