#[path = "support/schema.rs"]
mod schema;

use anyhow::Result;
use rosetta_database::{Database, webhooks::*};
use sqlx::Connection;
use std::{fs, path::Path};
use tokio::task::LocalSet;

const T1: &str = "2026-01-01T00:00:00Z";
const T2: &str = "2026-01-01T00:01:00Z";

async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    assert_eq!(db.site_name().await?.as_deref(), Some("Synthetic"));
    assert_eq!(
        db.password_hash("owner").await?.as_deref(),
        Some("synthetic-only")
    );
    let fields = Changes {
        name: Some("Test".into()),
        url: Some("https://sample.test/hook".into()),
        events: Some(vec!["post.created".into()]),
        secret_digest: Some("a".repeat(64)),
        ..Default::default()
    };
    let id = db
        .save_webhook(Save::Create { actor: 1 }, fields, T1)
        .await?
        .unwrap()
        .id;
    let make = |event: &str| Dispatch::New {
        endpoint: id,
        event: event.into(),
        payload: "{ \"id\" : 42 }".into(),
    };
    let skip = |_: &Endpoint, _: &str, _: &[u8]| -> Receipt { panic!("unexpected delivery") };
    assert!(matches!(
        db.simulate_webhook(make("post.deleted"), T1, skip).await?,
        Attempt::Skipped
    ));
    let sent = db
        .simulate_webhook(make("post.created"), T1, |ep, event, bytes| {
            assert!(ep.has_secret);
            assert_eq!(event, "post.created");
            assert_eq!(bytes, b"{ \"id\" : 42 }");
            Receipt {
                status_code: Some(503),
                error: Some("HTTP 503"),
                response_body: None,
            }
        })
        .await?;
    assert!(matches!(sent, Attempt::Recorded { .. }));
    let edit = Changes {
        active: Some(false),
        secret_digest: Some(String::new()),
        ..Default::default()
    };
    let updated = db.save_webhook(Save::Update(id), edit, T2).await?.unwrap();
    assert!(!updated.has_secret && !updated.active);
    assert!(matches!(
        db.simulate_webhook(make("post.created"), T2, skip).await?,
        Attempt::Skipped
    ));
    drop(db);
    let db = Database::connect(url).await?;
    let (rows, total) = db.webhook_deliveries(id, 20, 0).await?.unwrap();
    assert_eq!(total, 1);
    let key = rows[0].id;
    assert_eq!(rows[0].status_code, Some(503));
    let result = db
        .simulate_webhook(Dispatch::Retry(key), T2, |ep, event, bytes| {
            assert!(!ep.has_secret && !ep.active);
            assert_eq!(event, "post.created");
            assert_eq!(bytes, b"{ \"id\" : 42 }");
            Receipt {
                status_code: Some(202),
                error: None,
                response_body: Some("simulated"),
            }
        })
        .await?;
    assert!(matches!(result, Attempt::Recorded { .. }));
    let (rows, total) = db.webhook_deliveries(id, 20, 0).await?.unwrap();
    assert_eq!(total, 1);
    assert_eq!(rows[0].id, key);
    assert_eq!(rows[0].created_at, T1);
    assert_eq!(rows[0].delivered_at, T2);
    assert_eq!(
        db.webhooks(20, 0).await?.0[0].last_triggered_at.as_deref(),
        Some(T2)
    );
    assert!(db.delete_webhook(id).await?);
    assert!(matches!(
        db.simulate_webhook(Dispatch::Retry(key), T2, skip).await?,
        Attempt::Missing
    ));
    Ok(())
}

fn schema_37(driver: &str) -> Result<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut sql = String::new();
    for (_, path) in schema::registered(driver).range(..=37) {
        sql.push_str(&fs::read_to_string(root.join(path))?);
        sql.push('\n');
    }
    Ok(sql)
}

macro_rules! upgrade {
    ($url:expr, $conn:ty, $driver:literal, $absent:literal) => {{
        let url = $url;
        let mut conn = <$conn>::connect(url).await?;
        // Database::connect would migrate the fixture before the conflict is in place.
        sqlx::raw_sql(&schema_37($driver)?)
            .execute(&mut conn)
            .await?;
        let marker = "SELECT version FROM rosetta_rust_schema";
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_all(&mut conn)
                .await?,
            [37]
        );
        sqlx::raw_sql(
            "INSERT INTO site (id, name) VALUES (1, 'Synthetic');
            INSERT INTO users (id, username, password_hash, role, created_at)
                VALUES (1, 'owner', 'synthetic-only', 'super_admin', '2025-01-01T00:00:00Z');
            CREATE INDEX webhook_history ON users(id);",
        )
        .execute(&mut conn)
        .await?;
        let failed = Database::connect(url)
            .await
            .err()
            .expect("expected index conflict");
        assert!(failed.to_string().contains("migration 40"), "{failed:#}");
        assert!(
            format!("{failed:#}").contains("webhook_history"),
            "{failed:#}"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_all(&mut conn)
                .await?,
            [37]
        );
        assert!(
            sqlx::query_scalar::<_, bool>($absent)
                .fetch_one(&mut conn)
                .await?
        );
        sqlx::query("DROP INDEX webhook_history")
            .execute(&mut conn)
            .await?;
        lifecycle(url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_all(&mut conn)
                .await?,
            [schema::latest_version()]
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM webhook_deliveries")
                .fetch_one(&mut conn)
                .await?,
            0
        );
        sqlx::query("DROP INDEX webhook_last_attempt")
            .execute(&mut conn)
            .await?;
        let failed = Database::connect(url)
            .await
            .err()
            .expect("expected missing index");
        assert!(
            failed.to_string().contains("webhook_last_attempt"),
            "{failed:#}"
        );
    }};
}

#[tokio::test]
async fn webhooks_upgrade_sqlite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite:{}?mode=rwc",
        dir.path().join("webhooks.db").display()
    );
    upgrade!(
        &url,
        sqlx::SqliteConnection,
        "sqlite",
        "SELECT NOT EXISTS (SELECT 1 FROM sqlite_master
            WHERE name IN ('webhook_endpoints', 'webhook_deliveries', 'webhooks_latest'))"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "Only for a disposable v62 loopback PostgreSQL cluster"]
async fn webhooks_upgrade_postgres() -> Result<()> {
    let port = std::env::var("ROSETTA_V62_TEST_PORT")?.parse::<u16>()?;
    let base = format!("postgres://v62@127.0.0.1:{port}");
    let mut admin = sqlx::PgConnection::connect(&format!("{base}/postgres")).await?;
    let name = format!("v62_{}", rand::random::<u64>());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut admin)
        .await?;
    let url = format!("{base}/{name}");
    // Defer both errors and assertion panics until the scratch database is gone.
    let tasks = LocalSet::new();
    let outcome = tasks
        .run_until(tasks.spawn_local(async move {
            upgrade!(
                &url,
                sqlx::PgConnection,
                "postgres",
                "SELECT to_regclass('webhook_endpoints') IS NULL
                AND to_regclass('webhook_deliveries') IS NULL
                AND to_regclass('webhooks_latest') IS NULL"
            );
            Ok::<_, anyhow::Error>(())
        }))
        .await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut admin)
        .await?;
    outcome?
}
