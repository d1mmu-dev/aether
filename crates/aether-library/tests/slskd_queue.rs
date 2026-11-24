//! Queue/request transaction boundary; no remote calls or library writes.
use aether_core::profile::ProfileId;
use aether_db::{
    PgPool,
    slskd_downloads::{self as dl, CreateOutcome, DestRel, NewDownload},
};
use aether_jobs::queue;
use aether_library::slskd;
use std::time::Duration;
use uuid::Uuid;

async fn request(pool: &PgPool) -> NewDownload {
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO users(id,username,password_hash) VALUES($1,'queue-owner','x')")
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
    NewDownload::new(
        ProfileId::new(profile),
        "http://slskd.lan:5030",
        0,
        "peer",
        "remote\\track.flac",
        1000,
        1000,
        DestRel::parse("Artist/Album/track.flac").unwrap(),
    )
    .unwrap()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn one_request_one_bound_job_even_when_enqueued_twice(pool: PgPool) {
    let new = request(&pool).await;
    let CreateOutcome::Created(id) = slskd::enqueue(&pool, &new).await.unwrap() else {
        panic!("not created")
    };
    assert_eq!(
        slskd::enqueue(&pool, &new).await.unwrap(),
        CreateOutcome::Existing(id)
    );
    let stored = dl::load(&pool, id).await.unwrap().unwrap();
    let jobs = queue::claim(&pool, slskd::QUEUE, 10, Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(stored.job_id, Some(jobs[0].id));
    assert_eq!(
        jobs[0].payload,
        serde_json::json!({"kind":"slskd_download","downloadId":id})
    );
    assert_eq!(jobs[0].max_attempts, 5);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_current_bound_queue_attempt_can_claim(pool: PgPool) {
    let new = request(&pool).await;
    let CreateOutcome::Created(id) = slskd::enqueue(&pool, &new).await.unwrap() else {
        panic!()
    };
    let job = dl::load(&pool, id).await.unwrap().unwrap().job_id.unwrap();
    // Legacy standalone claims must not bypass a bound queue lease.
    assert!(dl::claim(&pool, id).await.unwrap().is_none());
    // Waiting is not an active worker lease.
    assert!(
        dl::claim_for_job(&pool, id, job, 1)
            .await
            .unwrap()
            .is_none()
    );
    let jobs = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap();
    let job = &jobs[0];
    assert!(
        dl::claim_for_job(&pool, id, Uuid::new_v4(), job.attempts)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        dl::claim_for_job(&pool, id, job.id, job.attempts + 1)
            .await
            .unwrap()
            .is_none()
    );
    let claimed = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.fence.attempt(), 1);
    assert!(dl::mark_enqueue_sent(&pool, claimed.fence).await.unwrap());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn expired_job_cannot_advance_request_even_before_reclaim(pool: PgPool) {
    let new = request(&pool).await;
    let CreateOutcome::Created(id) = slskd::enqueue(&pool, &new).await.unwrap() else {
        panic!()
    };
    let jobs = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap();
    let job = &jobs[0];
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!dl::mark_enqueue_sent(&pool, fence).await.unwrap());
    assert_eq!(
        dl::load(&pool, id).await.unwrap().unwrap().state,
        dl::State::Requested
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn enqueue_failure_rolls_back_request_and_job(pool: PgPool) {
    let new = request(&pool).await;
    sqlx::raw_sql("CREATE FUNCTION reject_queue() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'test queue rejection'; END $$;
        CREATE TRIGGER reject_queue BEFORE INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION reject_queue();")
        .execute(&pool).await.unwrap();
    assert!(slskd::enqueue(&pool, &new).await.is_err());
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM slskd_downloads), (SELECT count(*) FROM jobs)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn concurrent_enqueue_still_creates_one_job(pool: PgPool) {
    let new = request(&pool).await;
    let (a, b) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(slskd::enqueue(&pool, &new), slskd::enqueue(&pool, &new))
    })
    .await
    .unwrap();
    let (id, existing) = match (a.unwrap(), b.unwrap()) {
        (CreateOutcome::Created(id), CreateOutcome::Existing(other))
        | (CreateOutcome::Existing(other), CreateOutcome::Created(id)) => (id, other),
        other => panic!("unexpected result: {other:?}"),
    };
    assert_eq!(id, existing);
    let jobs = queue::claim(&pool, slskd::QUEUE, 10, Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(jobs.len(), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn queue_fence_records_publication_receipt_with_correct_bindings(pool: PgPool) {
    let new = request(&pool).await;
    let CreateOutcome::Created(id) = slskd::enqueue(&pool, &new).await.unwrap() else {
        panic!()
    };
    let jobs = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap();
    let job = &jobs[0];
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    assert!(dl::mark_enqueue_sent(&pool, fence).await.unwrap());
    assert!(
        dl::mark_remote_active(&pool, fence, Uuid::new_v4())
            .await
            .unwrap()
    );
    assert!(dl::mark_remote_succeeded(&pool, fence).await.unwrap());
    assert!(dl::begin_publish(&pool, fence).await.unwrap());
    let receipt = dl::Receipt {
        bytes: 1000,
        sha256: [7; 32],
    };
    assert!(
        dl::finish_publish(&pool, fence, receipt, false)
            .await
            .unwrap()
    );
    assert!(dl::mark_durable(&pool, fence).await.unwrap());
    let stored = dl::load(&pool, id).await.unwrap().unwrap();
    assert_eq!(stored.state, dl::State::Published);
    assert_eq!(stored.receipt, Some(receipt));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn lost_lease_during_publication_is_not_recorded_or_blindly_retried(pool: PgPool) {
    let new = request(&pool).await;
    let CreateOutcome::Created(id) = slskd::enqueue(&pool, &new).await.unwrap() else {
        panic!()
    };
    let jobs = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap();
    let job = &jobs[0];
    let fence = dl::claim_for_job(&pool, id, job.id, job.attempts)
        .await
        .unwrap()
        .unwrap()
        .fence;
    assert!(dl::mark_enqueue_sent(&pool, fence).await.unwrap());
    assert!(
        dl::mark_remote_active(&pool, fence, Uuid::new_v4())
            .await
            .unwrap()
    );
    assert!(dl::mark_remote_succeeded(&pool, fence).await.unwrap());
    assert!(dl::begin_publish(&pool, fence).await.unwrap());
    sqlx::query("UPDATE jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !dl::finish_publish(
            &pool,
            fence,
            dl::Receipt {
                bytes: 1000,
                sha256: [7; 32]
            },
            true
        )
        .await
        .unwrap()
    );
    let reclaimed = queue::claim(&pool, slskd::QUEUE, 1, Duration::from_secs(60))
        .await
        .unwrap();
    let recovered = dl::claim_for_job(&pool, id, job.id, reclaimed[0].attempts)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered.state, dl::State::NeedsReconcile);
    assert!(
        !dl::mark_failed(&pool, fence, dl::FailureReason::RemoteFailed)
            .await
            .unwrap()
    );
}
