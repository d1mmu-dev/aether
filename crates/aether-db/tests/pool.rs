//! The application pool's server-side limits (audit D-3).

#[sqlx::test(migrations = false)]
async fn pool_connections_carry_the_statement_limits(pool: sqlx::PgPool) {
    let url = std::env::var("DATABASE_URL").expect("sqlx::test sets DATABASE_URL");
    drop(pool);
    let app = aether_db::connect(&url).await.unwrap();
    let show = |name: &'static str| {
        let app = app.clone();
        async move {
            sqlx::query_scalar::<_, String>(&format!("SHOW {name}"))
                .fetch_one(&app)
                .await
                .unwrap()
        }
    };
    assert_eq!(show("statement_timeout").await, "1min");
    assert_eq!(show("idle_in_transaction_session_timeout").await, "5min");
    assert_eq!(show("jit").await, "off");
}
