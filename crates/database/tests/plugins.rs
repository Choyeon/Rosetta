use anyhow::Result;
use rosetta_database::{Database, plugins::*};
use serde_json::json;
use sqlx::Connection;

const NOW: &str = "2026-12-30T01:00:00Z";
fn sample(slug: &str) -> Manifest {
    Manifest {
        slug: slug.into(),
        name: "Synthetic".into(),
        version: "1.0".into(),
        description: String::new(),
        admin_menu: None,
        settings_schema: json!({"properties":{"count":{"default":4},"title":{}}}),
    }
}

async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Synthetic", "owner", "synthetic-only").await?;
    let mut one = sample("alpha");
    let two = sample("beta");
    let both = [one.clone(), two.clone()];
    // A failed audit insert must roll back the catalog edit too.
    assert!(db.scan_plugins(-1, &both, NOW).await.is_err());
    assert!(db.plugins().await?.is_empty());
    assert_eq!(
        db.scan_plugins(1, &both, NOW).await?,
        Scan {
            added: 2,
            refreshed: 0
        }
    );
    assert_eq!(db.scan_plugins(1, &both, NOW).await?, Scan::default());
    let change = |value| Change::Configure {
        values: serde_json::from_value(value).unwrap(),
        replace: false,
    };
    let (a, b) = tokio::join!(
        db.change_plugin(
            1,
            "alpha",
            change(json!({"title":"safe","extra":"ignored"})),
            NOW
        ),
        db.change_plugin(1, "alpha", change(json!({"count":9})), NOW)
    );
    a?;
    b?;
    db.change_plugin(1, "alpha", Change::Enable(true), NOW)
        .await?;
    assert!(matches!(
        db.change_plugin(1, "alpha", Change::Delete, NOW).await?,
        Outcome::Active
    ));
    assert!(matches!(
        db.change_plugin(1, "alpha", Change::Install(&one, Source::Upload), NOW)
            .await?,
        Outcome::Active
    ));
    db.scan_plugins(1, &[], NOW).await?;
    drop(db);
    let db = Database::connect(url).await?;
    let rows = db.plugins().await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(json!(rows[0].settings), json!({"count":9,"title":"safe"}));
    assert_eq!(rows[0].status, "active");
    one.version = "2.0".into();
    assert_eq!(db.scan_plugins(1, &[one], NOW).await?.refreshed, 1);
    assert_eq!(db.plugins().await?[0].manifest.version, "2.0");
    db.change_plugin(1, "alpha", Change::Enable(false), NOW)
        .await?;
    db.change_plugin(1, "alpha", Change::Delete, NOW).await?;
    assert!(db.plugins().await?.is_empty());
    Ok(())
}

macro_rules! upgrade {
    ($url:expr,$conn:ty,$dialect:literal) => {{
        let url = $url;
        let mut c = <$conn>::connect(url).await?;
        // Build schema 41 from its original scripts without assuming that 42 is still latest.
        for sql in [
            include_str!(concat!("../migrations/", $dialect, "/", "0001_initial.sql")),
            include_str!(concat!("../migrations/", "0002_taxonomies.sql")),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0003_revisions.sql"
            )),
            include_str!(concat!("../migrations/", "0004_drafts.sql")),
            include_str!(concat!("../migrations/", "0005_post_lifecycle.sql")),
            include_str!(concat!("../migrations/", "0006_scheduled_posts.sql")),
            include_str!(concat!("../migrations/", "0007_batch.sql")),
            include_str!(concat!("../migrations/", "0008_users.sql")),
            include_str!(concat!("../migrations/", "0009_profiles.sql")),
            include_str!(concat!("../migrations/", "0010_preferences.sql")),
            include_str!(concat!("../migrations/", "0011_titles.sql")),
            include_str!(concat!("../migrations/", "0012_avatars.sql")),
            include_str!(concat!("../migrations/", "0013_covers.sql")),
            include_str!(concat!("../migrations/", "0014_post_views.sql")),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0015_reading_history.sql"
            )),
            include_str!(concat!("../migrations/", "0016_post_likes.sql")),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0017_favorites.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0018_favorite_folders.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0019_post_creation.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0020_comments.sql"
            )),
            include_str!(concat!("../migrations/", "0021_comment_moderation.sql")),
            include_str!(concat!("../migrations/", "0022_comment_trash.sql")),
            include_str!(concat!("../migrations/", "0023_comment_replies.sql")),
            include_str!(concat!("../migrations/", "0024_comment_likes.sql")),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0025_comment_reactions.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0026_comment_reports.sql"
            )),
            include_str!(concat!("../migrations/", "0027_guest_comments.sql")),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0028_notifications.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0029_private_messages.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0030_post_series.sql"
            )),
            include_str!(concat!("../migrations/", "0031_seo_settings.sql")),
            include_str!(concat!("../migrations/", $dialect, "/", "0032_media.sql")),
            include_str!(concat!("../migrations/", $dialect, "/", "0033_gallery.sql")),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0034_content_entries.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0036_interaction.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0037_content_model.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0040_webhooks.sql"
            )),
            include_str!(concat!(
                "../migrations/",
                $dialect,
                "/",
                "0041_guestbook.sql"
            )),
        ] {
            sqlx::raw_sql(sql).execute(&mut c).await?;
        }
        sqlx::query("CREATE INDEX plugin_history ON users(id)")
            .execute(&mut c)
            .await?;
        assert!(Database::connect(url).await.is_err());
        let marker = "SELECT version FROM rosetta_rust_schema";
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_one(&mut c)
                .await?,
            41
        );
        sqlx::query("DROP INDEX plugin_history")
            .execute(&mut c)
            .await?;
        lifecycle(url).await?;
        assert!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_one(&mut c)
                .await?
                >= 42
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM plugin_audit WHERE slug='alpha'")
                .fetch_one(&mut c)
                .await?,
            7
        );
        sqlx::query("DROP INDEX plugin_history")
            .execute(&mut c)
            .await?;
        assert!(Database::connect(url).await.is_err());
    }};
}

#[tokio::test]
async fn plugins_sqlite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite:{}?mode=rwc",
        dir.path().join("plugins.db").display()
    );
    upgrade!(&url, sqlx::SqliteConnection, "sqlite");
    Ok(())
}

#[tokio::test]
#[ignore = "Requires a disposable v65 loopback cluster"]
async fn plugins_postgres() -> Result<()> {
    let port = std::env::var("ROSETTA_V65_TEST_PORT")?.parse::<u16>()?;
    let base = format!("postgres://v65@127.0.0.1:{port}");
    let mut admin = sqlx::PgConnection::connect(&format!("{base}/postgres")).await?;
    let name = format!("v65_{}", rand::random::<u64>());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut admin)
        .await?;
    let url = format!("{base}/{name}");
    upgrade!(&url, sqlx::PgConnection, "postgres");
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut admin)
        .await?;
    Ok(())
}
