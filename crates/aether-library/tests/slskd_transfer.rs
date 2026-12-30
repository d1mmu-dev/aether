//! Real loopback HTTP and PostgreSQL; no external Soulseek traffic.
use aether_core::{cipher::Cipher, identify::IdentifySwitch, profile::ProfileId};
use aether_db::{
    PgPool,
    settings_kv::{self, Key, KeyChange},
    slskd_downloads::{self as dl, CreateOutcome, DestRel, NewDownload},
};
use aether_jobs::{queue, queue::Job};
use aether_library::slskd::{
    self,
    transfer::{self, Context},
};
use aether_net::{Bases, Net, NetConfig};
use axum::{
    Json, Router,
    http::{Method, StatusCode, Uri},
    response::IntoResponse,
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
const TRANSFER: Uuid = Uuid::from_u128(123);
struct Stub {
    url: String,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn stub() -> Stub {
    stub_mode("success").await
}
async fn stub_mode(mode: &'static str) -> Stub {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let record = seen.clone();
    let saved: Arc<Mutex<Option<Value>>> = Arc::default();
    let app=Router::new().fallback(move |method:Method,uri:Uri,body:axum::body::Bytes| {
        let record=record.clone(); let saved=saved.clone();
        async move {
            record.lock().unwrap().push((method.to_string(),uri.path().into()));
            if method==Method::POST {
                let v:Value=serde_json::from_slice(&body).unwrap();
                let t=json!({"id":TRANSFER,"batchId":v["id"],"username":v["username"],"filename":v["files"][0]["filename"],"size":v["files"][0]["size"],"bytesTransferred":0,"state":"InProgress"});
                *saved.lock().unwrap()=Some(t.clone());
                if mode=="ambiguous" || mode=="lost" { return (StatusCode::CREATED,Json(json!({}))).into_response(); }
                if mode=="enqueue_failed" { *saved.lock().unwrap()=None; return StatusCode::INTERNAL_SERVER_ERROR.into_response(); }
                return (StatusCode::CREATED,Json(json!({"batch":{"id":v["id"],"username":v["username"],"transfers":[t]},"failures":[]}))).into_response();
            }
            if method==Method::DELETE { return if mode=="cancel_failed" {StatusCode::INTERNAL_SERVER_ERROR} else {StatusCode::OK}.into_response(); }
            if let Some(batch)=uri.path().strip_prefix("/api/v0/transfers/downloads/batches/") {
                // slskd keeps the batch even when queueing failed: empty, never 404.
                let saved=saved.lock().unwrap().clone();
                return match mode {
                    "ambiguous" => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                    "enqueue_failed" => Json(json!({"id":batch,"username":"peer","direction":"Download","transfers":[]})).into_response(),
                    _ => Json(json!({"id":batch,"username":"peer","transfers":saved.into_iter().collect::<Vec<_>>()})).into_response(),
                };
            }
            let Some(mut t)=saved.lock().unwrap().clone() else { return StatusCode::NOT_FOUND.into_response() };
            t["state"]=json!(match mode { "failed"=>"Completed, Errored", "unknown"=>"Completed", _=>"Completed, Succeeded" }); t["bytesTransferred"]=t["size"].clone();
            Json(t).into_response()
        }
    });
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { url, seen, task }
}
async fn setup(pool: &PgPool, url: &str) -> (Context, Uuid, Job) {
    setup_sized(pool, url, 1000).await
}
async fn setup_sized(pool: &PgPool, url: &str, size: u64) -> (Context, Uuid, Job) {
    let cipher = Arc::new(Cipher::random());
    settings_kv::save_slskd(pool, &cipher, Some(Some(url)), KeyChange::Keep)
        .await
        .unwrap();
    settings_kv::set_plain(pool, Key::SoulseekEnabled, Some(&json!(true)))
        .await
        .unwrap();
    let snap = settings_kv::slskd_connection(pool, &cipher).await.unwrap();
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO users(id,username,password_hash) VALUES($1,'transfer-owner','x')")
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
        url,
        snap.generation,
        "peer",
        "remote\\track.flac",
        size,
        size,
        DestRel::parse("Artist/Album/track.flac").unwrap(),
    )
    .unwrap();
    let CreateOutcome::Created(id) = slskd::enqueue(pool, &new).await.unwrap() else {
        panic!()
    };
    let job = queue::claim(pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    let net = Arc::new(Net::new(
        NetConfig::for_tests(Bases::all("http://127.0.0.1:9")),
        pool.clone(),
        IdentifySwitch::new(false, true),
    ));
    (
        Context {
            pool: pool.clone(),
            cipher,
            net,
            create_settle: Duration::from_millis(300),
        },
        id,
        job,
    )
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn cancellation_sends_only_the_identified_delete(pool: PgPool) {
    let server = stub().await;
    let (ctx, id, mut job) = setup(&pool, &server.url).await;
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    dl::mark_enqueue_sent(&pool, fence).await.unwrap();
    dl::mark_remote_active(&pool, fence, TRANSFER)
        .await
        .unwrap();
    let profile = dl::load(&pool, id).await.unwrap().unwrap().profile.unwrap();
    dl::request_cancel(&pool, profile, id).await.unwrap();
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    job = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Cancelled
    );
    assert_eq!(
        *server.seen.lock().unwrap(),
        vec![(
            "DELETE".into(),
            format!("/api/v0/transfers/downloads/peer/{TRANSFER}")
        )]
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn expired_request_is_not_posted(pool: PgPool) {
    let server = stub().await;
    sqlx::query("ALTER TABLE slskd_downloads ALTER COLUMN created_at SET DEFAULT (clock_timestamp()-interval '11 minutes')").execute(&pool).await.unwrap();
    let (ctx, id, job) = setup(&pool, &server.url).await;
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Failed);
    assert_eq!(row.failure_reason.as_deref(), Some("timed_out"));
    assert!(server.seen.lock().unwrap().is_empty());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn http_transfer_to_publication_and_real_scanner_import(pool: PgPool) {
    use aether_library::{
        ingest::RelPath,
        scan::LibraryCtx,
        slskd::publication::{self, Outcome, Roots},
    };
    use aether_test_support::{Tags, make_audio, require_ffmpeg};
    assert!(
        require_ffmpeg(),
        "ffmpeg required; no silent acceptance skip"
    );
    let dir = tempfile::tempdir().unwrap();
    let completed = dir.path().join("completed");
    let music = dir.path().join("music");
    std::fs::create_dir(&completed).unwrap();
    std::fs::create_dir(&music).unwrap();
    make_audio(
        &completed,
        "ready.flac",
        Tags {
            artist: Some("Network Artist".into()),
            album_artist: Some("Network Artist".into()),
            album: Some("Network Album".into()),
            title: Some("Network Song".into()),
            ..Tags::default()
        },
    );
    let original = std::fs::read(completed.join("ready.flac")).unwrap();
    let server = stub().await;
    let (ctx, id, job) = setup_sized(&pool, &server.url, original.len() as u64).await;
    let token = CancellationToken::new();
    let ready = transfer::run(&ctx, &job, &token).await.unwrap().unwrap();
    assert_eq!(ready.download.id, id);
    assert_eq!(
        publication::publish(
            &pool,
            ready.fence,
            Roots {
                completed,
                music: music.clone()
            },
            RelPath::parse("ready.flac").unwrap(),
            &token
        )
        .await
        .unwrap(),
        Outcome::Published
    );
    let scanner = queue::claim(&pool, "library", 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    let library = LibraryCtx {
        pool: pool.clone(),
        root: music.clone().into(),
        events: aether_core::events::EventBus::new(64),
        data_dir: dir.path().join("data"),
        ignore: Default::default(),
    };
    assert!(
        aether_library::jobs::run(&library, &scanner.payload, &token)
            .await
            .unwrap()
    );
    let track:(String,String,String)=sqlx::query_as("SELECT t.title,b.title,a.name FROM tracks t JOIN albums b ON b.id=t.album_id JOIN artists a ON a.id=b.artist_id WHERE t.path='Artist/Album/track.flac'").fetch_one(&pool).await.unwrap();
    assert_eq!(
        track,
        (
            "Network Song".into(),
            "Network Album".into(),
            "Network Artist".into()
        )
    );
    assert_eq!(
        std::fs::read(music.join("Artist/Album/track.flac")).unwrap(),
        original
    );
    assert!(queue::complete(&pool, &scanner).await.unwrap());
    assert!(queue::complete(&pool, &job).await.unwrap());
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn known_remote_failure_is_terminal_not_polled_forever(pool: PgPool) {
    let server = stub_mode("failed").await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    assert!(
        tokio::time::timeout(
            Duration::from_secs(3),
            transfer::run(&ctx, &job, &CancellationToken::new())
        )
        .await
        .unwrap()
        .unwrap()
        .is_none()
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Failed
    );
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn unknown_terminal_status_needs_reconcile(pool: PgPool) {
    let server = stub_mode("unknown").await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    assert!(
        tokio::time::timeout(
            Duration::from_secs(3),
            transfer::run(&ctx, &job, &CancellationToken::new())
        )
        .await
        .unwrap()
        .unwrap()
        .is_none()
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::NeedsReconcile
    );
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn disabled_network_does_not_orphan_a_request(pool: PgPool) {
    let server = stub().await;
    let (mut ctx, id, job) = setup(&pool, &server.url).await;
    ctx.net = Arc::new(Net::disabled());
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Failed
    );
    assert!(server.seen.lock().unwrap().is_empty());
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn ambiguous_creation_never_reposts_on_reclaim(pool: PgPool) {
    let server = stub_mode("ambiguous").await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::NeedsReconcile
    );
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert!(
        transfer::run(&ctx, &next, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(posts(&server), 1);
}
/// D-412: slskd answered the creation with an error and kept an empty batch (the peer did not
/// answer): after the settle time the request failed, not left for a person; one POST only.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_creation_slskd_could_not_queue_fails_after_its_batch_stays_empty(pool: PgPool) {
    let server = stub_mode("enqueue_failed").await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let started = std::time::Instant::now();
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Failed);
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "waited for the batch"
    );
    assert_eq!(posts(&server), 1);
}
/// D-412: the creation answer was lost but the batch shows the transfer: it is followed to
/// success without another POST.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_lost_creation_answer_is_found_in_its_batch(pool: PgPool) {
    let server = stub_mode("lost").await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    transfer::run(&ctx, &job, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::RemoteSucceeded
    );
    assert_eq!(posts(&server), 1);
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn changed_configuration_is_not_used_for_old_request(pool: PgPool) {
    let server = stub().await;
    let other = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    settings_kv::save_slskd(&pool, &ctx.cipher, Some(Some(&other.url)), KeyChange::Keep)
        .await
        .unwrap();
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        dl::load(&pool, id)
            .await
            .unwrap()
            .unwrap()
            .failure_reason
            .as_deref(),
        Some("settings_changed")
    );
    assert!(server.seen.lock().unwrap().is_empty());
    assert!(other.seen.lock().unwrap().is_empty());
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn nondurable_publication_is_not_mistaken_for_finished_network_work(pool: PgPool) {
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    dl::mark_enqueue_sent(&pool, fence).await.unwrap();
    dl::mark_remote_active(&pool, fence, TRANSFER)
        .await
        .unwrap();
    dl::mark_remote_succeeded(&pool, fence).await.unwrap();
    dl::begin_publish(&pool, fence).await.unwrap();
    dl::finish_publish(
        &pool,
        fence,
        dl::Receipt {
            bytes: 1000,
            sha256: [7; 32],
        },
        false,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert!(
        transfer::run(&ctx, &next, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::NeedsReconcile);
    assert_eq!(row.reconcile_reason.as_deref(), Some("not_durable"));
    assert_eq!(row.receipt.unwrap().bytes, 1000);
    assert!(server.seen.lock().unwrap().is_empty());
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn lease_loss_on_completion_is_retryable_and_resume_does_not_post_again(pool: PgPool) {
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    sqlx::raw_sql("CREATE FUNCTION expire_on_remote_success() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=NEW.job_id; RETURN NEW; END $$;
        CREATE TRIGGER expire_on_remote_success AFTER UPDATE ON slskd_downloads FOR EACH ROW WHEN(NEW.state='remote_succeeded' AND OLD.state='remote_active') EXECUTE FUNCTION expire_on_remote_success();")
        .execute(&pool).await.unwrap();
    assert!(matches!(
        transfer::run(&ctx, &job, &CancellationToken::new()).await,
        Err(aether_jobs::worker::JobError::Retry(_))
    ));
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    let ready = transfer::run(&ctx, &next, &CancellationToken::new())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.download.id, id);
    assert_eq!(ready.download.state, dl::State::RemoteSucceeded);
    assert_eq!(
        server
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == "POST")
            .count(),
        1
    );
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn owner_removed_before_post_never_creates_remote_work(pool: PgPool) {
    let server = stub().await;
    let (ctx, _id, job) = setup(&pool, &server.url).await;
    sqlx::raw_sql("CREATE FUNCTION remove_owner_on_send() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN DELETE FROM users WHERE username='transfer-owner'; RETURN NEW; END $$;
        CREATE TRIGGER remove_owner_on_send AFTER UPDATE ON slskd_downloads FOR EACH ROW WHEN(NEW.state='enqueue_sent' AND OLD.state='requested') EXECUTE FUNCTION remove_owner_on_send();")
        .execute(&pool).await.unwrap();
    assert!(
        transfer::run(&ctx, &job, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        server.seen.lock().unwrap().is_empty(),
        "owner gone before POST must not create then cancel remote work"
    );
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn expired_input_lease_cannot_successfully_finish_active_work(pool: PgPool) {
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        transfer::run(&ctx, &job, &CancellationToken::new()).await,
        Err(aether_jobs::worker::JobError::Retry(_))
    ));
    assert_eq!(dl::load(&pool, id).await.unwrap().unwrap().attempt, 0);
    assert!(server.seen.lock().unwrap().is_empty());
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn expired_identified_transfer_is_cancelled_then_failed(pool: PgPool) {
    let server = stub().await;
    sqlx::query("ALTER TABLE slskd_downloads ALTER COLUMN created_at SET DEFAULT (clock_timestamp()-interval '11 minutes')").execute(&pool).await.unwrap();
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    dl::mark_enqueue_sent(&pool, fence).await.unwrap();
    dl::mark_remote_active(&pool, fence, TRANSFER)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert!(
        transfer::run(&ctx, &next, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        dl::load(&pool, id)
            .await
            .unwrap()
            .unwrap()
            .failure_reason
            .as_deref(),
        Some("timed_out")
    );
    assert_eq!(
        *server.seen.lock().unwrap(),
        vec![(
            "DELETE".into(),
            format!("/api/v0/transfers/downloads/peer/{TRANSFER}")
        )]
    );
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn failed_cancel_preserves_request_for_reconciliation(pool: PgPool) {
    let server = stub_mode("cancel_failed").await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    dl::mark_enqueue_sent(&pool, fence).await.unwrap();
    dl::mark_remote_active(&pool, fence, TRANSFER)
        .await
        .unwrap();
    let profile = dl::load(&pool, id).await.unwrap().unwrap().profile.unwrap();
    dl::request_cancel(&pool, profile, id).await.unwrap();
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert!(
        transfer::run(&ctx, &next, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::NeedsReconcile
    );
    assert_eq!(server.seen.lock().unwrap().len(), 1);
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn deleting_owner_cancels_transfer_and_settles_tombstone(pool: PgPool) {
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    dl::mark_enqueue_sent(&pool, fence).await.unwrap();
    dl::mark_remote_active(&pool, fence, TRANSFER)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE username='transfer-owner'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    assert!(
        transfer::run(&ctx, &next, &CancellationToken::new())
            .await
            .unwrap()
            .is_none()
    );
    assert!(dl::load(&pool, id).await.unwrap().is_none());
    assert_eq!(
        *server.seen.lock().unwrap(),
        vec![(
            "DELETE".into(),
            format!("/api/v0/transfers/downloads/peer/{TRANSFER}")
        )]
    );
}
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn one_post_and_identified_poll_reach_remote_succeeded(pool: PgPool) {
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let ready = tokio::time::timeout(
        Duration::from_secs(5),
        transfer::run(&ctx, &job, &CancellationToken::new()),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(ready.download.id, id);
    assert_eq!(ready.download.state, dl::State::RemoteSucceeded);
    assert_eq!(
        dl::load(&pool, id)
            .await
            .unwrap()
            .unwrap()
            .remote_transfer_id,
        Some(TRANSFER)
    );
    let seen = server.seen.lock().unwrap().clone();
    assert_eq!(seen.iter().filter(|(m, _)| m == "POST").count(), 1);
    assert!(
        seen.iter().any(
            |(m, p)| m == "GET" && p == &format!("/api/v0/transfers/downloads/peer/{TRANSFER}")
        )
    );
}

type ConsumerDirs = (
    aether_library::slskd::consumer::Config,
    std::path::PathBuf,
    std::path::PathBuf,
);
fn consumer_config(dir: &std::path::Path) -> ConsumerDirs {
    let (completed, music) = (dir.join("completed"), dir.join("music"));
    std::fs::create_dir_all(&completed).unwrap();
    std::fs::create_dir_all(&music).unwrap();
    (
        aether_library::slskd::consumer::Config::new(&completed, &music).unwrap(),
        completed,
        music,
    )
}
async fn run_handler(
    ctx: Context,
    config: aether_library::slskd::consumer::Config,
    job: Job,
) -> Result<(), aether_jobs::worker::JobError> {
    let handler = aether_library::slskd::consumer::handler(ctx, config);
    handler(
        job,
        aether_jobs::worker::JobCtx {
            cancel: CancellationToken::new(),
        },
    )
    .await
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_joins_transfer_to_publication_and_scanner_job(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let batch = dl::load(&pool, id).await.unwrap().unwrap().batch_id;
    let folder = completed.join(batch.hyphenated().to_string());
    std::fs::create_dir(&folder).unwrap();
    let bytes = vec![7u8; 1000];
    std::fs::write(folder.join("track.flac"), &bytes).unwrap();
    run_handler(ctx, config, job).await.unwrap();
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Published);
    assert_eq!(
        std::fs::read(music.join("Artist/Album/track.flac")).unwrap(),
        bytes
    );
    let scans: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE queue='library' AND payload->>'path'='Artist/Album/track.flac'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(scans, 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_publishes_under_the_library_root_in_effect_for_the_job(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (_unused, completed, old_music) = consumer_config(dir.path());
    let new_music = dir.path().join("organized");
    std::fs::create_dir_all(&new_music).unwrap();
    let root = aether_library::scan::LibraryRoot::new(old_music.clone());
    let config =
        aether_library::slskd::consumer::Config::with_root(&completed, root.clone()).unwrap();
    // The library is switched after the worker was configured, before the job runs.
    root.set(new_music.clone());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let batch = dl::load(&pool, id).await.unwrap().unwrap().batch_id;
    let folder = completed.join(batch.hyphenated().to_string());
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("track.flac"), vec![7u8; 1000]).unwrap();
    run_handler(ctx, config, job).await.unwrap();
    assert!(new_music.join("Artist/Album/track.flac").is_file());
    assert!(!old_music.join("Artist").exists());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_retries_and_publishes_nothing_when_the_switched_root_overlaps(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (_unused, completed, music) = consumer_config(dir.path());
    let root = aether_library::scan::LibraryRoot::new(music.clone());
    let config =
        aether_library::slskd::consumer::Config::with_root(&completed, root.clone()).unwrap();
    root.set(dir.path().to_path_buf()); // contains the completed directory
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let batch = dl::load(&pool, id).await.unwrap().unwrap().batch_id;
    let folder = completed.join(batch.hyphenated().to_string());
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("track.flac"), vec![7u8; 1000]).unwrap();
    let result = run_handler(ctx, config, job).await;
    assert!(
        matches!(result, Err(aether_jobs::worker::JobError::Retry(_))),
        "{result:?}"
    );
    assert!(!music.join("Artist").exists());
    assert!(!dir.path().join("Artist").exists());
}

// slskd 0.26.2 persists a transfer's terminal success before it moves the file from its
// incomplete folder into the completed one, so the consumer can see success first.
async fn handler_with(
    ctx: Context,
    config: aether_library::slskd::consumer::Config,
    job: Job,
    cancel: CancellationToken,
) -> Result<(), aether_jobs::worker::JobError> {
    let handler = aether_library::slskd::consumer::handler(ctx, config);
    handler(job, aether_jobs::worker::JobCtx { cancel }).await
}
async fn wait_state(pool: &PgPool, id: Uuid, state: dl::State) {
    for _ in 0..400 {
        if dl::load(pool, id).await.unwrap().map(|r| r.state) == Some(state) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("download never reached {state:?}");
}
async fn batch_folder(pool: &PgPool, id: Uuid, completed: &std::path::Path) -> std::path::PathBuf {
    let batch = dl::load(pool, id).await.unwrap().unwrap().batch_id;
    completed.join(batch.hyphenated().to_string())
}
/// Like slskd's `Files.MoveFile` on one filesystem: the folder and the complete file appear
/// by rename only once the delay elapsed.
fn move_in_later(
    staging: std::path::PathBuf,
    folder: std::path::PathBuf,
    bytes: Vec<u8>,
    after: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("track.flac"), &bytes).unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::rename(staging.join("track.flac"), folder.join("track.flac")).unwrap();
    })
}
fn posts(server: &Stub) -> usize {
    server
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == "POST")
        .count()
}
fn deletes(server: &Stub) -> usize {
    server
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == "DELETE")
        .count()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_waits_for_the_file_slskd_moves_after_reporting_success(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let folder = batch_folder(&pool, id, &completed).await;
    let bytes = vec![9u8; 1000];
    let mover = move_in_later(
        dir.path().join("incomplete"),
        folder,
        bytes.clone(),
        Duration::from_millis(1500),
    );
    tokio::time::timeout(Duration::from_secs(20), run_handler(ctx, config, job))
        .await
        .unwrap()
        .unwrap();
    mover.await.unwrap();
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Published, "{row:?}");
    assert_eq!(
        std::fs::read(music.join("Artist/Album/track.flac")).unwrap(),
        bytes
    );
    let scans: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE queue='library' AND payload->>'path'='Artist/Album/track.flac'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(scans, 1);
    assert_eq!(posts(&server), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_waits_while_a_cross_device_move_is_still_writing(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let folder = batch_folder(&pool, id, &completed).await;
    std::fs::create_dir(&folder).unwrap();
    let bytes = vec![5u8; 1000];
    std::fs::write(folder.join("track.flac"), &bytes[..400]).unwrap();
    let rest = bytes[400..].to_vec();
    let target = folder.join("track.flac");
    let writer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(target)
            .unwrap();
        f.write_all(&rest).unwrap();
    });
    tokio::time::timeout(Duration::from_secs(20), run_handler(ctx, config, job))
        .await
        .unwrap()
        .unwrap();
    writer.await.unwrap();
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Published, "{row:?}");
    assert_eq!(
        std::fs::read(music.join("Artist/Album/track.flac")).unwrap(),
        bytes
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_missing_completed_file_fails_only_at_the_original_deadline(pool: PgPool) {
    // Revised (was: fails at once). The file may still be moved in, so the request waits, but
    // only until its original created_at + 10 minutes, which no retry or reclaim extends.
    sqlx::query("ALTER TABLE slskd_downloads ALTER COLUMN created_at SET DEFAULT (clock_timestamp()-interval '9 minutes 56 seconds')").execute(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (config, _completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(20), run_handler(ctx, config, job))
        .await
        .unwrap()
        .unwrap();
    let waited = started.elapsed();
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Failed);
    assert_eq!(row.failure_reason.as_deref(), Some("source_missing"));
    assert!(
        waited >= Duration::from_secs(2),
        "gave up after {waited:?}, before the deadline"
    );
    assert!(!music.join("Artist").exists());
    assert_eq!((posts(&server), deletes(&server)), (1, 0));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn owner_cancel_while_waiting_for_the_file_cancels_without_publication(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, _completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let profile = dl::load(&pool, id).await.unwrap().unwrap().profile.unwrap();
    let canceller = {
        let pool = pool.clone();
        tokio::spawn(async move {
            wait_state(&pool, id, dl::State::RemoteSucceeded).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            dl::request_cancel(&pool, profile, id).await.unwrap();
        })
    };
    tokio::time::timeout(Duration::from_secs(20), run_handler(ctx, config, job))
        .await
        .unwrap()
        .unwrap();
    canceller.await.unwrap();
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Cancelled
    );
    assert!(!music.join("Artist").exists());
    assert_eq!((posts(&server), deletes(&server)), (1, 0));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn worker_stop_while_waiting_keeps_remote_success_and_resume_never_reposts(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let (cipher, net) = (ctx.cipher.clone(), ctx.net.clone());
    let token = CancellationToken::new();
    let stopper = {
        let (pool, token) = (pool.clone(), token.clone());
        tokio::spawn(async move {
            wait_state(&pool, id, dl::State::RemoteSucceeded).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            token.cancel();
        })
    };
    let result = tokio::time::timeout(
        Duration::from_secs(20),
        handler_with(ctx, config.clone(), job.clone(), token),
    )
    .await
    .unwrap();
    stopper.await.unwrap();
    assert!(
        matches!(result, Err(aether_jobs::worker::JobError::Retry(_))),
        "{result:?}"
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::RemoteSucceeded
    );
    assert!(!music.join("Artist").exists());
    // The move lands while no worker runs; the next attempt publishes it without a new POST.
    let folder = batch_folder(&pool, id, &completed).await;
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("track.flac"), vec![3u8; 1000]).unwrap();
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap()
        .remove(0);
    let ctx = Context {
        pool: pool.clone(),
        cipher,
        net,
        create_settle: Duration::from_millis(300),
    };
    tokio::time::timeout(Duration::from_secs(20), run_handler(ctx, config, next))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Published
    );
    assert_eq!(
        std::fs::read(music.join("Artist/Album/track.flac")).unwrap(),
        vec![3u8; 1000]
    );
    assert_eq!(posts(&server), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn lease_lost_while_waiting_is_retryable_and_publishes_nothing(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let folder = batch_folder(&pool, id, &completed).await;
    let expirer = {
        let pool = pool.clone();
        let job = job.id;
        tokio::spawn(async move {
            wait_state(&pool, id, dl::State::RemoteSucceeded).await;
            // Let the handler enter its wait for the file before the lease goes.
            tokio::time::sleep(Duration::from_millis(300)).await;
            sqlx::query(
                "UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1",
            )
            .bind(job)
            .execute(&pool)
            .await
            .unwrap();
            // The file arrives only after the lease is gone: this attempt must not publish it.
            tokio::time::sleep(Duration::from_millis(200)).await;
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("track.flac"), vec![1u8; 1000]).unwrap();
        })
    };
    let result = tokio::time::timeout(Duration::from_secs(20), run_handler(ctx, config, job))
        .await
        .unwrap();
    expirer.await.unwrap();
    assert!(
        matches!(result, Err(aether_jobs::worker::JobError::Retry(_))),
        "{result:?}"
    );
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::RemoteSucceeded
    );
    assert!(!music.join("Artist").exists());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_never_follows_a_symlinked_completed_folder(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, completed, music) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("track.flac"), vec![2u8; 1000]).unwrap();
    std::os::unix::fs::symlink(&elsewhere, batch_folder(&pool, id, &completed).await).unwrap();
    // Refused promptly: a link is not a file still being moved, so there is no wait.
    tokio::time::timeout(Duration::from_secs(10), run_handler(ctx, config, job))
        .await
        .unwrap()
        .unwrap();
    let row = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(row.state, dl::State::Failed);
    assert_eq!(row.failure_reason.as_deref(), Some("ingest_failed"));
    assert!(!music.join("Artist").exists());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn consumer_settled_request_is_a_successful_noop(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let (config, _c, _m) = consumer_config(dir.path());
    let server = stub().await;
    let (ctx, id, job) = setup(&pool, &server.url).await;
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    assert!(
        dl::mark_failed(&pool, fence, dl::FailureReason::RemoteFailed)
            .await
            .unwrap()
    );
    run_handler(ctx, config, job).await.unwrap();
    assert!(server.seen.lock().unwrap().is_empty());
}

#[test]
fn consumer_roots_must_be_distinct_existing_absolute_directories() {
    use aether_library::slskd::consumer::Config;
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    std::fs::create_dir_all(music.join("incoming")).unwrap();
    let other = dir.path().join("completed");
    std::fs::create_dir(&other).unwrap();
    assert!(Config::new(&other, &music).is_ok());
    assert!(Config::new(&music.join("incoming"), &music).is_err());
    assert!(Config::new(dir.path(), &music).is_err());
    assert!(Config::new(&music, &music).is_err());
    assert!(Config::new(&dir.path().join("missing"), &music).is_err());
    assert!(Config::new(std::path::Path::new("relative"), &music).is_err());
}
