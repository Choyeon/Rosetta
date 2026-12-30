//! Upgrade real v1 SQLite files, including rejected and interrupted upgrades.

#[path = "support/schema.rs"]
mod schema;

use std::{fs, path::Path};

use anyhow::Result;
use rosetta_database::{Database, DraftInput, Kind, Term};
use schema::latest_version;
use sqlx::SqlitePool;

const V1: &str = include_str!("../migrations/sqlite/0001_initial.sql");
const V2: &str = include_str!("../migrations/0002_taxonomies.sql");
const V3: &str = include_str!("../migrations/sqlite/0003_revisions.sql");
const V4: &str = include_str!("../migrations/0004_drafts.sql");
const V6: &str = include_str!("../migrations/0006_scheduled_posts.sql");

#[tokio::test]
async fn v5_schedule_index_failure_rolls_back_and_allows_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("v5.db");
    let url=seed_v1(&path,&format!("{V2}{V3}{V4}{V5}
        UPDATE draft_clock SET version=23;
        INSERT INTO post_drafts VALUES ('notes',1,'notes','reviewed',23,'Title','Text','2025-01-01 12:00:00');
        CREATE INDEX post_drafts_due ON posts(slug)")).await?;
    let before = fs::read(&path)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(before, fs::read(&path)?);
    assert_eq!(schema_versions(&url).await?, [5]);
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX post_drafts_due")
        .execute(&pool)
        .await?;
    pool.close().await;
    let db = Database::connect(&url).await?;
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    let draft = db.draft("notes").await?.unwrap();
    assert_eq!(draft.version, 23);
    assert_eq!(draft.body, "Text");
    assert!(draft.scheduled_at.is_none());
    assert!(
        db.schedule_draft("notes", 23, Some("2032-01-01T00:00:00.000000000Z"))
            .await?
            .is_some()
    );
    drop(db);
    let db = Database::connect(&url).await?;
    assert_eq!(db.scheduled(1, 0).await?[0].slug, "notes");
    Ok(())
}

#[tokio::test]
async fn a_mismatched_v6_marker_or_layout_fails_closed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, sql) in [
        ("old", "UPDATE rosetta_rust_schema SET version=5"),
        ("new", "UPDATE rosetta_rust_schema SET version=7"),
        (
            "layout",
            "ALTER TABLE post_drafts RENAME COLUMN scheduled_at TO unknown",
        ),
    ] {
        let path = dir.path().join(name);
        let url = seed_v1(&path, &format!("{V2}{V3}{V4}{V5}{V6}{sql}")).await?;
        let before = fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err());
        assert_eq!(before, fs::read(&path)?);
    }
    Ok(())
}

const V5: &str = include_str!("../migrations/0005_post_lifecycle.sql");

#[tokio::test]
async fn v4_upgrade_keeps_the_working_copy_and_round_trips_a_snapshot_after_restart() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let url = seed_v1(
        &dir.path().join("v4.db"),
        &format!(
            "{V2}{V3}{V4}
             INSERT INTO post_revisions (post_slug,revision_number,title,body,word_count)
                 VALUES ('notes',1,'Earlier','Original',1);
             INSERT INTO terms (kind,slug,name) VALUES ('tag','spring','春');
             INSERT INTO post_terms VALUES ('notes','tag','spring');
             UPDATE draft_clock SET version = 23;
             INSERT INTO post_drafts VALUES ('notes', 1, 'notes', 'reviewed', 23, 'Private', 'Text', '2024-04-01 12:00:00');
             INSERT INTO draft_terms VALUES ('notes','tag','spring');"
        ),
    )
    .await?;
    assert_eq!(schema_versions(&url).await?, [4]);
    let db = Database::connect(&url).await?;
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    let post = db.post("notes").await?.unwrap();
    assert_eq!(post.generation, 0);
    assert!(!post.withdrawn);
    let draft = db.draft("notes").await?.unwrap();
    assert_eq!(draft.version, 23);
    assert_eq!(draft.base_version.as_deref(), Some("reviewed"));
    let id = db.trash_post("notes", Some(draft.version)).await?.unwrap();
    assert!(id > 23);
    drop(db);

    let db = Database::connect(&url).await?;
    assert_eq!(db.trash_count().await?, 1);
    assert_eq!(db.restore_trash(id).await?.as_deref(), Some("notes"));
    let restored = db.post("notes").await?.unwrap();
    assert!(restored.generation > id);
    assert_eq!(restored.published_at, post.published_at);
    assert_eq!(restored.body, post.body);
    assert_eq!(restored.tags, post.tags);
    assert_eq!(db.revision("notes", 1).await?.unwrap().body, "Original");
    let current = db.draft("notes").await?.unwrap();
    assert!(current.version > id);
    assert_eq!(current.saved_at, draft.saved_at);
    assert_eq!(current.tags, draft.tags);
    assert_eq!(current.body, draft.body);
    assert_eq!(current.base_version, draft.base_version);
    Ok(())
}

#[tokio::test]
async fn incomplete_v5_and_failed_upgrade_preserve_the_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, extra) in [
        ("conflict", "CREATE INDEX trash_terms ON posts(slug)".into()),
        ("missing", format!("{V5}DROP TABLE trash_revisions")),
        (
            "layout",
            format!("{V5}ALTER TABLE post_trash RENAME COLUMN title TO missing"),
        ),
        (
            "future",
            format!("{V5}UPDATE rosetta_rust_schema SET version = 6"),
        ),
        ("clock", format!("{V5}UPDATE posts SET generation = 20")),
    ] {
        let path = dir.path().join(name);
        let url = seed_v1(&path, &format!("{V2}{V3}{V4}{extra}")).await?;
        let before = fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err(), "opened {name}");
        assert_eq!(fs::read(&path)?, before, "changed {name}");
    }
    Ok(())
}

#[tokio::test]
async fn v3_upgrade_preserves_revisions_then_reopens_a_private_draft() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = seed_v1(
        &dir.path().join("v3.db"),
        &format!(
            "{V2}{V3}
             INSERT INTO post_revisions (post_slug,revision_number,title,body,word_count)
             VALUES ('notes',1,'Earlier','Original',1);
             INSERT INTO terms (kind,slug,name) VALUES ('tag','spring','春');
             INSERT INTO post_terms VALUES ('notes','tag','spring');"
        ),
    )
    .await?;
    assert_eq!(schema_versions(&url).await?, [3]);
    let db = Database::connect(&url).await?;
    assert_eq!(db.draft_count().await?, 0);
    let input = DraftInput {
        slug: "notes",
        title: "",
        body: "\nTitle later & <body>",
        category: None,
        tags: &[],
        base_version: Some("original"),
    };
    let version = db.save_draft(input.clone(), None).await?.unwrap();
    drop(db);

    let db = Database::connect(&url).await?;
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    let draft = db.draft("notes").await?.unwrap();
    assert_eq!(draft.version, version);
    assert_eq!(draft.body, input.body);
    assert_eq!(draft.base_version.as_deref(), input.base_version);
    assert!(draft.tags.is_empty());
    let post = db.post("notes").await?.unwrap();
    assert_eq!(post.body, "Hello & <world>");
    assert_eq!(post.tags[0].slug, "spring");
    assert_eq!(db.revision("notes", 1).await?.unwrap().body, "Original");
    Ok(())
}

#[tokio::test]
async fn partial_v4_and_failed_v3_upgrade_do_not_change_the_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, extra) in [
        ("conflict", "CREATE INDEX draft_terms ON posts(slug)".into()),
        ("missing", format!("{V4}DROP TABLE draft_terms")),
        (
            "layout",
            format!("{V4}ALTER TABLE post_drafts RENAME COLUMN title TO missing"),
        ),
        ("clock", format!("{V4}DELETE FROM draft_clock")),
        (
            "future",
            format!("{V4}UPDATE rosetta_rust_schema SET version = 5"),
        ),
    ] {
        let path = dir.path().join(name);
        let url = seed_v1(&path, &format!("{V2}{V3}{extra}")).await?;
        let before = fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err(), "opened {name}");
        assert_eq!(fs::read(&path)?, before, "changed {name}");
    }
    Ok(())
}

#[tokio::test]
async fn v2_upgrade_preserves_assignments_and_only_records_committed_text_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = seed_v1(
        &dir.path().join("v2.db"),
        &format!(
            "{V2}
        INSERT INTO terms (kind,slug,name) VALUES ('tag','spring','春');
        INSERT INTO post_terms VALUES ('notes','tag','spring');"
        ),
    )
    .await?;
    assert_eq!(schema_versions(&url).await?, [2]);
    let db = Database::connect(&url).await?;
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    let post = db.post("notes").await?.unwrap();
    assert_eq!(post.tags[0].name, "春");
    assert!(db.update("notes", &post.title, &post.body).await?);
    assert!(
        db.update_with_terms(
            "notes",
            "Failed",
            "Discard",
            None,
            Some(&["missing".into()])
        )
        .await
        .is_err()
    );
    assert!(db.revisions("notes", 10, 0).await?.is_empty());
    assert!(db.update("notes", "Edited", "Edit & <edit>").await?);
    let db = Database::connect(&url).await?;
    let rows = db.revisions("notes", 10, 0).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].revision_number, 1);
    let old = db.revision("notes", rows[0].id).await?.unwrap();
    assert_eq!(old.body, post.body);
    assert_eq!(old.summary.title, post.title);
    assert_eq!(old.summary.word_count, post.word_count);
    assert_eq!(db.post("notes").await?.unwrap().tags, post.tags);
    Ok(())
}

#[tokio::test]
async fn v3_invalid_layout_and_failed_final_step_do_not_change_the_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, ddl) in [
        (
            "partial",
            format!("{V2}{V3}ALTER TABLE post_revisions RENAME COLUMN body TO missing"),
        ),
        (
            "future",
            format!("{V2}{V3}UPDATE rosetta_rust_schema SET version = 4"),
        ),
        (
            "conflict",
            "CREATE INDEX post_revisions ON posts(slug)".to_string(),
        ),
    ] {
        let path = dir.path().join(name);
        let url = seed_v1(&path, &ddl).await?;
        let before = fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err(), "opened {name}");
        assert_eq!(fs::read(&path)?, before, "changed {name}");
    }
    Ok(())
}

async fn seed_v1(path: &Path, extra: &str) -> Result<String> {
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let pool = SqlitePool::connect(&url).await?;
    sqlx::raw_sql(V1).execute(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO site VALUES (1, 'Notebook');
         INSERT INTO users VALUES (1, 'original', 'original-hash');
         INSERT INTO posts (id, author_id, slug, title, body, excerpt, word_count, published_at)
         VALUES (7, 1, 'notes', '笔记', 'Hello & <world>', 'Hello & <world>', 2,
                 '2024-02-29 12:34:56')",
    )
    .execute(&pool)
    .await?;
    if !extra.is_empty() {
        sqlx::raw_sql(extra).execute(&pool).await?;
    }
    pool.close().await;
    Ok(url)
}

async fn schema_versions(url: &str) -> Result<Vec<i64>> {
    let pool = SqlitePool::connect(url).await?;
    let versions = sqlx::query_scalar("SELECT version FROM rosetta_rust_schema")
        .fetch_all(&pool)
        .await?;
    pool.close().await;
    Ok(versions)
}

#[tokio::test]
async fn v1_upgrades_once_without_losing_the_site_owner_or_posts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = seed_v1(&dir.path().join("upgrade.db"), "").await?;
    assert_eq!(schema_versions(&url).await?, [1]);

    for _ in 0..2 {
        let db = Database::connect(&url).await?;
        assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
        assert_eq!(db.site_name().await?.as_deref(), Some("Notebook"));
        assert_eq!(
            db.password_hash("original").await?.as_deref(),
            Some("original-hash")
        );
        assert_eq!(db.post_count().await?, 1);
        let post = db.post("notes").await?.unwrap();
        assert_eq!(post.title, "笔记");
        assert_eq!(post.body, "Hello & <world>");
        assert_eq!(post.word_count, 2);
        assert_eq!(post.published_at, "2024-02-29 12:34:56");
        assert!(post.category.is_none());
        assert!(post.tags.is_empty());
        assert_eq!(db.posts().await?[0].body, "Hello & <world>");
    }
    Ok(())
}

#[tokio::test]
async fn v1_upgrade_keeps_utc_archive_groups_and_stable_pagination() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("archive.db");
    let url = seed_v1(&path, "").await?;
    let pool = SqlitePool::connect(&url).await?;
    sqlx::raw_sql(
        "INSERT INTO posts (id, author_id, slug, title, body, excerpt, word_count, published_at)
         VALUES (8, 1, 'new-year', 'New year', 'New year', 'New year', 2,
                 '2025-01-01 00:00:00'),
                (9, 1, 'same-month', 'Same month', 'Same month', 'Same month', 2,
                 '2024-02-01 00:00:00')",
    )
    .execute(&pool)
    .await?;
    pool.close().await;

    let db = Database::connect(&url).await?;
    let years = db.archive_counts(None, None).await?;
    assert_eq!(years.len(), 2);
    assert_eq!(years[0].year, 2025);
    assert_eq!(years[0].count, 1);
    assert_eq!(years[0].months[0].month, 1);
    assert_eq!(years[1].year, 2024);
    assert_eq!(years[1].count, 2);
    assert_eq!(years[1].months[0].month, 2);
    assert_eq!(years[1].months[0].count, 2);

    let first = db.archive_posts(2024, Some(2), 1, 0).await?;
    assert_eq!(
        first
            .iter()
            .map(|post| post.slug.as_str())
            .collect::<Vec<_>>(),
        ["notes"]
    );
    let second = db.archive_posts(2024, Some(2), 1, 1).await?;
    assert_eq!(
        second
            .iter()
            .map(|post| post.slug.as_str())
            .collect::<Vec<_>>(),
        ["same-month"]
    );

    let sitemap = db.sitemap_posts().await?;
    assert_eq!(
        sitemap
            .iter()
            .map(|post| post.slug.as_str())
            .collect::<Vec<_>>(),
        ["new-year", "notes", "same-month"]
    );
    assert!(sitemap.iter().all(|post| post.body.is_empty()));
    Ok(())
}

#[tokio::test]
async fn v1_upgrade_accepts_taxonomies_for_existing_posts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = seed_v1(&dir.path().join("taxonomy.db"), "").await?;
    let db = Database::connect(&url).await?;
    let category = Term {
        slug: "notes".into(),
        name: "笔记".into(),
        name_en: "Notes".into(),
        name_ja: "ノート".into(),
        name_zh_hant: "筆記".into(),
    };
    let tag = Term {
        slug: "rust".into(),
        name: "Rust".into(),
        name_en: "Rust".into(),
        name_ja: "Rust".into(),
        name_zh_hant: "Rust".into(),
    };
    assert!(db.create_term(Kind::Category, &category).await?);
    assert!(db.create_term(Kind::Tag, &tag).await?);
    assert!(
        db.update_with_terms(
            "notes",
            "笔记",
            "Hello & <world>",
            Some("notes"),
            Some(&["rust".into()])
        )
        .await?
    );
    let post = db.post("notes").await?.unwrap();
    assert_eq!(post.category.as_ref(), Some(&category));
    assert_eq!(post.tags, [tag]);
    assert_eq!(db.term(Kind::Category, "notes").await?.unwrap().count, 1);
    assert_eq!(db.term(Kind::Tag, "rust").await?.unwrap().count, 1);
    Ok(())
}

#[tokio::test]
async fn incompatible_schemas_are_refused_without_changing_the_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, ddl) in [
        (
            "wrong-columns",
            "ALTER TABLE posts RENAME COLUMN body TO unrelated",
        ),
        ("legacy", "CREATE TABLE alembic_version (version_num TEXT)"),
        (
            "extra-marker-data",
            "ALTER TABLE rosetta_rust_schema ADD COLUMN data TEXT DEFAULT 'preserve'",
        ),
        (
            "view-as-marker",
            "DROP TABLE rosetta_rust_schema;
             CREATE VIEW rosetta_rust_schema AS SELECT 1 AS version",
        ),
        ("missing-version", "DELETE FROM rosetta_rust_schema"),
        (
            "future-version",
            "PRAGMA ignore_check_constraints = ON;
             UPDATE rosetta_rust_schema SET version = 999",
        ),
        (
            "ambiguous-version",
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO rosetta_rust_schema VALUES (2)",
        ),
    ] {
        let path = dir.path().join(name);
        let url = seed_v1(&path, ddl).await?;
        let before = fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err(), "opened {name}");
        assert_eq!(fs::read(&path)?, before, "changed {name}");
    }
    Ok(())
}

#[tokio::test]
async fn v2_requires_a_complete_layout_and_matching_singleton_version() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, ddl) in [
        ("partial", "DROP TABLE post_terms"),
        ("downgrade", "UPDATE rosetta_rust_schema SET version = 1"),
        ("future", "UPDATE rosetta_rust_schema SET version = 3"),
        (
            "wrong-id",
            "PRAGMA ignore_check_constraints = ON;
             UPDATE rosetta_rust_schema SET id = 2",
        ),
    ] {
        let path = dir.path().join(name);
        let url = seed_v1(&path, &format!("{V2}\n{ddl}")).await?;
        let before = fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err(), "opened {name}");
        assert_eq!(fs::read(&path)?, before, "changed {name}");
    }
    Ok(())
}

#[tokio::test]
async fn ddl_conflict_rolls_back_the_whole_upgrade_and_allows_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("conflict.db");
    let url = seed_v1(&path, "CREATE INDEX post_terms_by_term ON posts(slug)").await?;
    let before = fs::read(&path)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(schema_versions(&url).await?, [1]);
    assert_eq!(fs::read(&path)?, before);

    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX post_terms_by_term")
        .execute(&pool)
        .await?;
    pool.close().await;
    let db = Database::connect(&url).await?;
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    assert_eq!(db.post("notes").await?.unwrap().title, "笔记");
    Ok(())
}

#[tokio::test]
async fn v6_batch_upgrade_can_retry_without_losing_identity_or_schedule() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("v6.db");
    let url=seed_v1(&path,&format!("{V2}{V3}{V4}{V5}{V6}
        INSERT INTO terms (kind,slug,name) VALUES ('tag','spring','Spring');
        UPDATE draft_clock SET version=23;
        INSERT INTO post_drafts VALUES ('notes',1,'notes','reviewed',23,'Draft','Body','2025-01-01 12:00:00','2096-02-29T23:59:59.125000000Z');
        CREATE INDEX post_keys_latest ON posts(slug)")).await?;
    let before = fs::read(&path)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(before, fs::read(&path)?);
    assert_eq!(schema_versions(&url).await?, [6]);
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX post_keys_latest")
        .execute(&pool)
        .await?;
    pool.close().await;
    let db = Database::connect(&url).await?;
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    let rows = db
        .management_posts(rosetta_database::batch::Filter::Scheduled, 2, 0)
        .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].draft_version, Some(23));
    assert_eq!(db.management_terms().await?[0].term.slug, "spring");
    drop(db);
    let db = Database::connect(&url).await?;
    assert_eq!(db.selected_posts(&[rows[0].id]).await?[0].slug, "notes");
    Ok(())
}

#[tokio::test]
async fn v7_accounts_roll_back_then_retry_and_reject_partial_layout() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("v7.db");
    let batch = include_str!("../migrations/0007_batch.sql");
    let url = seed_v1(
        &path,
        &format!(
            "{V2}{V3}{V4}{V5}{V6}{batch}
        CREATE INDEX drafts_by_author ON posts(slug)"
        ),
    )
    .await?;
    let before = fs::read(&path)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(fs::read(&path)?, before);
    assert_eq!(schema_versions(&url).await?, [7]);
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX drafts_by_author")
        .execute(&pool)
        .await?;
    pool.close().await;
    let db = Database::connect(&url).await?;
    assert_eq!(
        db.user(1).await?.unwrap().role,
        rosetta_database::Role::SuperAdmin
    );
    assert_eq!(db.article_author("notes").await?, Some(1));
    drop(db);
    let db = Database::connect(&url).await?;
    assert_eq!(db.user(1).await?.unwrap().username, "original");
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    drop(db);
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE users RENAME COLUMN role TO bogus")
        .execute(&pool)
        .await?;
    pool.close().await;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[tokio::test]
async fn v8_profile_migration_rollback_retry_restart_and_missing_index() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("v8.db");
    let v7 = include_str!("../migrations/0007_batch.sql");
    let v8 = include_str!("../migrations/0008_users.sql");
    let url = seed_v1(
        &path,
        &format!(
            "{V2}{V3}{V4}{V5}{V6}{v7}{v8}
             INSERT INTO users(id,username,password_hash,role,is_active,is_banned,version)
             VALUES(2,'other','fixture','editor',FALSE,TRUE,7);
             CREATE INDEX users_email_unique ON posts(slug)"
        ),
    )
    .await?;
    let before = fs::read(&path)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(fs::read(&path)?, before);
    assert_eq!(schema_versions(&url).await?, [8]);
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX users_email_unique")
        .execute(&pool)
        .await?;
    pool.close().await;
    let db = Database::connect(&url).await?;
    let mut p = db.user_profile(2).await?.unwrap();
    assert_eq!((p.user.version, p.user.session_version), (7, 7));
    assert!(p.user.email.is_none() && p.user.nickname.is_none());
    assert!(!p.user.is_active && p.user.is_banned);
    assert_eq!(p.user.role, rosetta_database::Role::Editor);
    assert_eq!(p.avatar_source, "auto");
    assert_eq!(db.article_author("notes").await?, Some(1));
    assert!(db.password_hash("other").await?.as_deref() == Some("fixture"));
    p.user.email = Some("restored@example.test".into());
    p.bio = Some("行一\n行二".into());
    assert!(db.save_profile(&p).await?.is_ok());
    drop(db);
    let db = Database::connect(&url).await?;
    let saved = db.user_profile(2).await?.unwrap();
    assert_eq!((saved.user.version, saved.user.session_version), (8, 7));
    assert_eq!(saved.user.email, p.user.email);
    assert_eq!(saved.bio, p.bio);
    drop(db);
    assert_eq!(schema_versions(&url).await?, [i64::from(latest_version())]);
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX users_email_unique")
        .execute(&pool)
        .await?;
    pool.close().await;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}
