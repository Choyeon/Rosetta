use anyhow::Result;
use rosetta_database::{Database, themes::Theme};
use sqlx::Connection;

const NOW: &str = "2026-01-01T00:00:00Z";
fn row(slug: &str) -> Theme {
    Theme {
        id: 0,
        slug: slug.into(),
        source: "local".into(),
        manifest: "{}".into(),
        mods: "{}".into(),
        active_slot: None,
        installed_at: NOW.into(),
        updated_at: NOW.into(),
        activated_at: None,
    }
}

async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    assert_eq!(db.site_name().await?.as_deref(), Some("Synthetic"));
    db.edit_themes(1, "scan", NOW, |rows| {
        rows.push(row("reed"));
        rows.push(row("pine"));
        Ok::<_, ()>(())
    })
    .await?
    .unwrap();
    for slug in ["pine", "reed"] {
        db.edit_themes(1, "activate", NOW, |rows| {
            for r in rows {
                r.active_slot = (r.slug == slug).then_some(1);
            }
            Ok::<_, ()>(())
        })
        .await?
        .unwrap();
    }
    let snapshot = db.themes().await?;
    assert_eq!(snapshot[0].active_slot, Some(1));
    // A late slot conflict, a rejected plan, and an audit FK failure all roll back.
    assert!(
        db.edit_themes(1, "activate", NOW, |rows| {
            rows[0].mods = r#"{"width":800}"#.into();
            rows[1].active_slot = Some(1);
            Ok::<_, ()>(())
        })
        .await
        .is_err()
    );
    assert!(
        db.edit_themes(1, "reject", NOW, |rows| {
            rows.clear();
            Err::<(), _>("reject")
        })
        .await?
        .is_err()
    );
    assert!(
        db.edit_themes(999, "delete", NOW, |rows| {
            rows.clear();
            Ok::<_, ()>(())
        })
        .await
        .is_err()
    );
    drop(db);
    assert_eq!(Database::connect(url).await?.themes().await?, snapshot);
    Ok(())
}

macro_rules! upgrade {
    ($url:expr,$conn:ty) => {{
        let url = $url;
        let db = Database::connect(url).await?;
        db.install("Synthetic", "owner", "synthetic-only").await?;
        drop(db);
        let mut conn = <$conn>::connect(url).await?;
        sqlx::raw_sql(
            "DROP TABLE theme_audit; DROP TABLE themes;
            UPDATE rosetta_rust_schema SET version=42;
            CREATE INDEX theme_history ON users(id);",
        )
        .execute(&mut conn)
        .await?;
        assert!(Database::connect(url).await.is_err());
        let marker = "SELECT version FROM rosetta_rust_schema";
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_one(&mut conn)
                .await?,
            42
        );
        sqlx::query("DROP INDEX theme_history")
            .execute(&mut conn)
            .await?;
        lifecycle(url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_one(&mut conn)
                .await?,
            44
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM theme_audit")
                .fetch_one(&mut conn)
                .await?,
            5
        );
        sqlx::raw_sql("DROP INDEX theme_active; CREATE INDEX theme_active ON themes(active_slot);")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(url).await.is_err());
    }};
}

#[tokio::test]
async fn themes_sqlite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite:{}", dir.path().join("themes.db").display());
    upgrade!(&url, sqlx::SqliteConnection);
    Ok(())
}

#[tokio::test]
#[ignore = "Only for an isolated v67 PostgreSQL cluster"]
async fn themes_postgres() -> Result<()> {
    let port = std::env::var("ROSETTA_V67_TEST_PORT")?.parse::<u16>()?;
    let base = format!("postgres://v67@127.0.0.1:{port}");
    let mut admin = sqlx::PgConnection::connect(&format!("{base}/postgres")).await?;
    let name = format!("v67_{}", rand::random::<u64>());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut admin)
        .await?;
    let url = format!("{base}/{name}");
    upgrade!(&url, sqlx::PgConnection);
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut admin)
        .await?;
    Ok(())
}
