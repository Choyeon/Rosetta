//! Exercise the storage contract with isolated, newly created databases.

use anyhow::Result;
use rosetta_database::Database;
use sqlx::SqlitePool;

#[path = "support/adjacent.rs"]
mod adjacent;
#[path = "support/by_id.rs"]
mod by_id;
#[path = "support/hot.rs"]
mod hot;

#[tokio::test]
async fn installed_only_open_never_bootstraps_an_empty_database() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("mount.db");
    let url = format!("sqlite://{}", path.display());
    assert!(Database::connect_installed(&url).await.is_err());
    assert!(!path.exists());
    std::fs::File::create(&path)?;
    assert!(Database::connect_installed(&url).await.is_err());
    let empty = SqlitePool::connect(&url).await?;
    let tables: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table'")
        .fetch_one(&empty)
        .await?;
    assert_eq!(tables, 0);
    empty.close().await;
    let db = Database::connect(&url).await?;
    assert!(Database::connect_installed(&url).await.is_err());
    db.install("Installed", "owner", "fixture").await?;
    let reopened = Database::connect_installed(&url).await?;
    assert_eq!(reopened.site_name().await?.as_deref(), Some("Installed"));
    Ok(())
}

#[tokio::test]
async fn hot_window_backfill_visibility_and_limit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    hot::ranking(&format!("sqlite://{}", dir.path().join("hot.db").display())).await
}

#[tokio::test]
async fn hot_views_are_atomic_and_follow_the_original_article() -> Result<()> {
    let dir = tempfile::tempdir()?;
    hot::reads(&format!("sqlite://{}", dir.path().join("hot.db").display())).await
}

#[path = "support/recommended.rs"]
mod recommended;

#[tokio::test]
async fn recommended_paging_exploration_and_home_deduplication() -> Result<()> {
    let dir = tempfile::tempdir()?;
    recommended::pagination(&format!("sqlite://{}", dir.path().join("rec.db").display())).await
}

#[tokio::test]
async fn recommended_live_visibility_and_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    recommended::visibility(&format!("sqlite://{}", dir.path().join("rec.db").display())).await
}

#[tokio::test]
async fn recommended_reader_weights_and_paging() -> Result<()> {
    let dir = tempfile::tempdir()?;
    recommended::weights(&format!("sqlite://{}", dir.path().join("rec.db").display())).await
}

#[tokio::test]
async fn recommended_reader_visibility_clear_and_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    recommended::reader_lifecycle(&format!("sqlite://{}", dir.path().join("rec.db").display()))
        .await
}

#[path = "support/similar.rs"]
mod similar;

#[tokio::test]
async fn by_id_and_slug_cache_keys_track_publication_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    by_id::publication_time(&format!(
        "sqlite://{}",
        dir.path().join("time.db").display()
    ))
    .await
}

#[tokio::test]
async fn by_id_tracks_the_current_row_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    by_id::lifecycle(&format!("sqlite://{}", dir.path().join("id.db").display())).await
}

#[tokio::test]
async fn by_id_reads_body_and_terms_from_one_snapshot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    by_id::snapshots(&format!(
        "sqlite://{}",
        dir.path().join("snapshot.db").display()
    ))
    .await
}

#[tokio::test]
async fn similar_rechecks_visibility_versions_and_slug_ownership() -> Result<()> {
    let dir = tempfile::tempdir()?;
    similar::visibility(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("similar.db").display()
    ))
    .await
}

#[tokio::test]
async fn similar_engagement_tracks_only_the_live_publication() -> Result<()> {
    let dir = tempfile::tempdir()?;
    similar::engagement(&format!(
        "sqlite://{}",
        dir.path().join("heat.db").display()
    ))
    .await
}

#[tokio::test]
async fn similar_bounds_matches_and_supplements_in_utc_order() -> Result<()> {
    similar::bounds("sqlite::memory:").await
}

#[tokio::test]
async fn adjacent_follows_public_utc_order_across_connections() -> Result<()> {
    let dir = tempfile::tempdir()?;
    adjacent::timeline(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("links.db").display()
    ))
    .await
}

async fn installed() -> Result<Database> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Rosetta", "owner", "test-hash").await?;
    Ok(db)
}

#[tokio::test]
async fn setup_survives_reopen_and_rejects_a_second_owner() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("site.db").display());
    let db = Database::connect(&url).await?;
    assert!(db.site_name().await?.is_none());
    db.install("My Journal", "owner", "original").await?;
    db.publish("first", "First", "Hello").await?;
    drop(db);

    let db = Database::connect(&url).await?;
    assert!(db.install("Other", "other", "replacement").await.is_err());
    assert_eq!(db.site_name().await?.as_deref(), Some("My Journal"));
    assert_eq!(
        db.password_hash("owner").await?.as_deref(),
        Some("original")
    );
    assert!(db.password_hash("other").await?.is_none());
    assert_eq!(db.post_count().await?, 1);
    Ok(())
}

#[tokio::test]
async fn installation_rolls_back_site_when_owner_insert_fails() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("rollback.db").display());
    let db = Database::connect(&url).await?;
    let pool = SqlitePool::connect(&url).await?;
    sqlx::query(
        "INSERT INTO users (id, username, password_hash) VALUES (1, 'reserved', 'test-hash')",
    )
    .execute(&pool)
    .await?;
    assert!(
        db.install("Incomplete", "admin", "test-hash")
            .await
            .is_err()
    );
    assert!(db.site_name().await?.is_none());
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn legacy_and_unrecognized_schemas_are_rejected_without_writing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (file, ddl) in [
        ("legacy", "CREATE TABLE alembic_version (version_num TEXT)"),
        ("other", "CREATE TABLE unrelated (id INTEGER)"),
        ("view", "CREATE VIEW example AS SELECT 1"),
        (
            "wrong_version",
            "CREATE TABLE rosetta_rust_schema (version INTEGER);
            INSERT INTO rosetta_rust_schema VALUES (2);
            CREATE TABLE site (id INTEGER);
            CREATE TABLE users (id INTEGER);
            CREATE TABLE posts (id INTEGER)",
        ),
    ] {
        let path = dir.path().join(file);
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let pool = SqlitePool::connect(&url).await?;
        sqlx::raw_sql(ddl).execute(&pool).await?;
        pool.close().await;
        let before = std::fs::read(&path)?;
        assert!(Database::connect(&url).await.is_err(), "opened {file}");
        assert_eq!(std::fs::read(&path)?, before, "changed {file}");
    }
    Ok(())
}

#[tokio::test]
async fn duplicate_slug_is_distinct_from_invalid_or_uninstalled_writes() -> Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    assert!(db.publish("post", "Title", "Text").await.is_err());
    db.install("Blog", "owner", "hash").await?;
    assert!(db.publish("post", "Title", "  ").await.is_err());
    assert!(db.publish("post", "Title", "Original").await?);
    assert!(!db.publish("post", "Replacement", "Changed").await?);
    assert_eq!(db.post("post").await?.unwrap().body, "Original");
    Ok(())
}

#[tokio::test]
async fn edits_refresh_unicode_excerpt_and_word_count_preserving_publication_time() -> Result<()> {
    let db = installed().await?;
    assert!(db.publish("hello", "Title", "初版").await?);
    let before = db.post("hello").await?.unwrap();
    assert_eq!(before.word_count, 2);
    assert_eq!(before.published_at.len(), 19);
    assert_eq!(&before.published_at[10..11], " ");
    let excerpt = format!("{}🌱", "文".repeat(159));
    let full = format!("{excerpt}Rust 2026 日本");
    assert!(db.update("hello", "New title", &full).await?);
    let detail = db.post("hello").await?.unwrap();
    assert_eq!(detail.body, full);
    assert_eq!(detail.word_count, 163);
    assert_eq!(detail.published_at, before.published_at);
    let page = db.posts().await?;
    assert_eq!(page[0].body, excerpt);
    assert_eq!(page[0].title, "New title");
    assert_eq!(page[0].word_count, detail.word_count);
    Ok(())
}

#[tokio::test]
async fn deleting_twice_and_updating_a_missing_post_do_not_recreate_it() -> Result<()> {
    let db = installed().await?;
    db.publish("hello", "Title", "Body").await?;
    assert!(db.delete("hello").await?);
    assert!(!db.delete("hello").await?);
    assert!(!db.update("hello", "New title", "New body").await?);
    assert!(db.post("hello").await?.is_none());
    assert_eq!(db.post_count().await?, 0);
    Ok(())
}

#[tokio::test]
async fn pagination_is_stable_and_sitemap_is_not_limited_to_the_feed() -> Result<()> {
    let db = installed().await?;
    for i in 0..23 {
        db.publish(&format!("entry-{i:02}"), "Title", "Body")
            .await?;
    }
    assert_eq!(db.post_count().await?, 23);
    let latest = db.posts().await?;
    assert_eq!(latest.len(), 20);
    assert_eq!(latest[0].slug, "entry-22");
    assert_eq!(latest[19].slug, "entry-03");
    let tail = db.posts_page(20, 20).await?;
    assert_eq!(tail.len(), 3);
    assert_eq!(tail[0].slug, "entry-02");
    assert!(db.posts_page(20, 23).await?.is_empty());
    assert!(db.posts_page(-1, 0).await.is_err());
    assert!(db.posts_page(20, -1).await.is_err());
    let sitemap = db.sitemap_posts().await?;
    assert_eq!(sitemap.len(), 23);
    for (i, post) in sitemap.iter().enumerate() {
        assert_eq!(post.slug, format!("entry-{i:02}"));
        assert!(post.body.is_empty());
    }
    Ok(())
}

#[path = "support/history.rs"]
mod history;

#[tokio::test]
async fn history_deduplicates_across_connections_and_isolates_accounts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    history::concurrent_reads(&format!(
        "sqlite://{}",
        dir.path().join("history.db").display()
    ))
    .await
}

#[tokio::test]
async fn history_tracks_the_original_through_reuse_and_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    history::lifecycle(&format!(
        "sqlite://{}",
        dir.path().join("history.db").display()
    ))
    .await
}

#[path = "support/likes.rs"]
mod likes;

#[tokio::test]
async fn likes_serialize_toggles_and_isolate_readers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    likes::concurrent(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("likes.db").display()
    ))
    .await
}

#[tokio::test]
async fn likes_follow_original_on_reuse_and_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    likes::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("likes.db").display()
    ))
    .await
}

#[tokio::test]
async fn likes_change_public_rankings_and_page_by_publication() -> Result<()> {
    let dir = tempfile::tempdir()?;
    likes::ranking(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("likes.db").display()
    ))
    .await
}

#[path = "support/favorites.rs"]
mod favorites;

#[tokio::test]
async fn favorite_notes_compare_the_current_record_and_delete_only_the_owner_row() -> Result<()> {
    let dir = tempfile::tempdir()?;
    favorites::notes(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("notes.db").display()
    ))
    .await
}

#[tokio::test]
async fn favorites_preserve_record_identity_and_isolate_concurrent_readers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    favorites::concurrent(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("favorites.db").display()
    ))
    .await
}

#[tokio::test]
async fn favorites_follow_original_on_reuse_and_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    favorites::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("favorites.db").display()
    ))
    .await
}

#[tokio::test]
async fn folder_counts_owner_lifecycle_and_concurrent_moves() -> Result<()> {
    let dir = tempfile::tempdir()?;
    favorites::folders(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("folders.db").display()
    ))
    .await
}
