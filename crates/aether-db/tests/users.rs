use aether_db::PgPool;
use aether_db::users::{self, ROLE_ADMIN, ROLE_USER, Registration};
use uuid::Uuid;

async fn register(pool: &PgPool, name: &str) -> Registration {
    users::register(pool, Uuid::now_v7(), name, "hash")
        .await
        .unwrap()
}

async fn open_registration(pool: &PgPool) {
    sqlx::query("UPDATE system_settings SET registration_open = true")
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn set_password_bumps_token_version(pool: PgPool) {
    let Registration::Created(user) = register(&pool, "ana").await else {
        panic!("expected Created")
    };
    let mut conn = pool.acquire().await.unwrap();
    let mut set = async |hash: &'static str, seen: i32| {
        users::set_password(&mut conn, user.id, hash, Some(seen)).await
    };
    assert_eq!(set("new-hash", 0).await.unwrap(), Some(1));
    assert_eq!(set("newer", 1).await.unwrap(), Some(2));
    // A stale version (one a concurrent change already replaced) writes nothing.
    assert_eq!(set("stale", 1).await.unwrap(), None);
    drop(conn);
    assert_eq!(users::bump_token_version(&pool, user.id).await.unwrap(), 3);
    let found = users::find_by_id(&pool, user.id).await.unwrap().unwrap();
    assert_eq!(found.password_hash, "newer");
    assert_eq!(found.token_version, 3);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn delete_unless_last_admin_guards_the_only_admin(pool: PgPool) {
    use users::Deletion;
    let Registration::Created(admin) = register(&pool, "ana").await else {
        panic!("expected Created")
    };
    open_registration(&pool).await;
    let Registration::Created(plain) = register(&pool, "ben").await else {
        panic!("expected Created")
    };
    assert_eq!(
        users::delete_unless_last_admin(&pool, admin.id)
            .await
            .unwrap(),
        Deletion::LastAdmin
    );
    assert_eq!(
        users::delete_unless_last_admin(&pool, Uuid::now_v7())
            .await
            .unwrap(),
        Deletion::NotFound
    );
    // A non-admin is always deletable.
    assert_eq!(
        users::delete_unless_last_admin(&pool, plain.id)
            .await
            .unwrap(),
        Deletion::Deleted
    );
    assert_eq!(users::count(&pool).await.unwrap(), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn create_by_admin_rejects_duplicate_ignoring_case(pool: PgPool) {
    let first = users::create_by_admin(&pool, Uuid::now_v7(), "Ana", "h", ROLE_USER)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.role, ROLE_USER);
    assert!(first.onboarding_complete);
    let dup = users::create_by_admin(&pool, Uuid::now_v7(), "aNA", "h", ROLE_ADMIN)
        .await
        .unwrap();
    assert_eq!(dup.unwrap_err(), users::Taken);
    assert_eq!(users::list(&pool).await.unwrap().len(), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn delete_reports_whether_a_row_existed(pool: PgPool) {
    let Registration::Created(user) = register(&pool, "ana").await else {
        panic!("expected Created")
    };
    assert!(users::delete(&pool, user.id).await.unwrap());
    assert!(!users::delete(&pool, user.id).await.unwrap());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn first_user_is_admin(pool: PgPool) {
    let Registration::Created(user) = register(&pool, "ana").await else {
        panic!("expected Created")
    };
    assert_eq!(user.role, ROLE_ADMIN);
    assert!(!user.onboarding_complete);
    assert_eq!(user.token_version, 0);
    assert_eq!(users::count(&pool).await.unwrap(), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn registration_is_closed_after_the_first_user_by_default(pool: PgPool) {
    register(&pool, "ana").await;
    assert!(!users::registration_open(&pool).await.unwrap());
    assert!(matches!(register(&pool, "ben").await, Registration::Closed));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn open_registration_creates_plain_users(pool: PgPool) {
    register(&pool, "ana").await;
    open_registration(&pool).await;
    let Registration::Created(user) = register(&pool, "ben").await else {
        panic!("expected Created")
    };
    assert_eq!(user.role, ROLE_USER);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn usernames_are_unique_ignoring_case(pool: PgPool) {
    register(&pool, "Ana").await;
    open_registration(&pool).await;
    assert!(matches!(
        register(&pool, "ana").await,
        Registration::UsernameTaken
    ));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn find_by_username_ignores_case(pool: PgPool) {
    register(&pool, "Ana").await;
    let found = users::find_by_username(&pool, "ANA")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.username, "Ana");
    assert!(
        users::find_by_username(&pool, "nobody")
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn find_by_id_and_complete_onboarding(pool: PgPool) {
    let Registration::Created(user) = register(&pool, "ana").await else {
        panic!()
    };
    users::set_onboarding_complete(&pool, user.id)
        .await
        .unwrap();
    let found = users::find_by_id(&pool, user.id).await.unwrap().unwrap();
    assert!(found.onboarding_complete);
    assert!(
        users::find_by_id(&pool, Uuid::now_v7())
            .await
            .unwrap()
            .is_none()
    );
}

/// Review focus 1: simultaneous first sign-ups must not produce two admins.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn concurrent_first_registrations_make_exactly_one_admin(pool: PgPool) {
    let mut tasks = Vec::new();
    for i in 0..8 {
        let pool = pool.clone();
        tasks.push(tokio::spawn(async move {
            users::register(&pool, Uuid::now_v7(), &format!("user{i}"), "hash")
                .await
                .unwrap()
        }));
    }
    let mut created = 0;
    let mut closed = 0;
    for task in tasks {
        match task.await.unwrap() {
            Registration::Created(user) => {
                assert_eq!(user.role, ROLE_ADMIN);
                created += 1;
            }
            Registration::Closed => closed += 1,
            Registration::UsernameTaken => panic!("names are distinct"),
        }
    }
    assert_eq!((created, closed), (1, 7));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn set_role_unless_last_admin_refuses_last_admin(pool: PgPool) {
    use users::RoleChange;
    let Registration::Created(admin) = register(&pool, "ana").await else {
        panic!("expected Created")
    };
    open_registration(&pool).await;
    let Registration::Created(other) = register(&pool, "ben").await else {
        panic!("expected Created")
    };
    // The only admin cannot be demoted.
    assert_eq!(
        users::set_role_unless_last_admin(&pool, admin.id, ROLE_USER)
            .await
            .unwrap(),
        RoleChange::LastAdmin
    );
    let found = users::find_by_id(&pool, admin.id).await.unwrap().unwrap();
    assert_eq!(found.role, ROLE_ADMIN);
    // With a second admin, the first can step down.
    assert_eq!(
        users::set_role_unless_last_admin(&pool, other.id, ROLE_ADMIN)
            .await
            .unwrap(),
        RoleChange::Changed
    );
    assert_eq!(
        users::set_role_unless_last_admin(&pool, admin.id, ROLE_USER)
            .await
            .unwrap(),
        RoleChange::Changed
    );
    let found = users::find_by_id(&pool, admin.id).await.unwrap().unwrap();
    assert_eq!(found.role, ROLE_USER);
    assert_eq!(
        users::set_role_unless_last_admin(&pool, Uuid::now_v7(), ROLE_USER)
            .await
            .unwrap(),
        RoleChange::NotFound
    );
}

/// D-390: the Rust username key decides, so look-alike spellings cannot both exist.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn look_alike_names_cannot_coexist(pool: PgPool) {
    assert!(matches!(
        register(&pool, "ivy").await,
        Registration::Created(_)
    ));
    open_registration(&pool).await;
    assert!(matches!(
        register(&pool, "\u{130}vy").await,
        Registration::UsernameTaken
    ));
    let taken = users::create_by_admin(&pool, Uuid::now_v7(), "i\u{307}vy", "h", ROLE_USER)
        .await
        .unwrap();
    assert!(taken.is_err());
    let found = users::find_by_username(&pool, "ＩＶＹ")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.username, "ivy");
    assert_eq!(
        users::sign_in_lookup(&pool, "İvy").await.unwrap().fold,
        "ivy"
    );
}

/// Accounts made before the key are filled at start; one whose key is taken stays findable by name.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn older_accounts_get_their_key_and_a_clash_stays_findable(pool: PgPool) {
    for name in ["Zoë", "zoe\u{308}"] {
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role) VALUES ($1, $2, 'h', 'user')",
        )
        .bind(Uuid::now_v7())
        .bind(name)
        .execute(&pool)
        .await
        .unwrap();
    }
    assert_eq!(users::backfill_username_keys(&pool).await.unwrap(), 1);
    let keys: Vec<Option<String>> =
        sqlx::query_scalar("SELECT username_key FROM users ORDER BY created_at, id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(keys, [Some("zoe".to_owned()), None]);
    let clash = users::find_by_username(&pool, "zoe\u{308}").await.unwrap();
    assert_eq!(clash.map(|u| u.username).as_deref(), Some("zoe\u{308}"));
    assert_eq!(users::backfill_username_keys(&pool).await.unwrap(), 0);
}
