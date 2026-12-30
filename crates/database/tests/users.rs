#[path = "support/schema.rs"]
mod schema;
#[path = "support/users.rs"]
mod users;
use anyhow::Result;
use rosetta_database::Database;

async fn installed() -> Result<Database> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Test", "owner", "test-hash").await?;
    Ok(db)
}
#[tokio::test]
async fn user_directory_filters_before_count_and_limit() -> Result<()> {
    users::directory(&installed().await?).await
}
#[tokio::test]
async fn password_reset_protects_owner_and_only_one_version_wins() -> Result<()> {
    users::reset(&installed().await?).await
}
#[tokio::test]
async fn concurrent_access_updates_have_one_winner() -> Result<()> {
    users::permissions(&installed().await?).await
}
#[tokio::test]
async fn drafts_timers_bulk_and_trash_preserve_author() -> Result<()> {
    users::authorship(&installed().await?).await
}

#[tokio::test]
async fn unique_identity_and_filtered_profile_search() -> Result<()> {
    users::profiles(&installed().await?).await
}

#[tokio::test]
async fn concurrent_profile_writes_keep_sessions_but_invalidate_old_forms() -> Result<()> {
    users::profile_race(&installed().await?).await
}

#[tokio::test]
async fn preference_race() -> Result<()> {
    users::preference_race(&installed().await?).await
}

#[tokio::test]
async fn public_authors() -> Result<()> {
    users::public_authors(&installed().await?).await
}

#[tokio::test]
async fn upgraded_accounts_stay_private_until_the_owner_opts_in() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("old.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    for sql in [
        include_str!("../migrations/sqlite/0001_initial.sql"),
        include_str!("../migrations/0002_taxonomies.sql"),
        include_str!("../migrations/sqlite/0003_revisions.sql"),
        include_str!("../migrations/0004_drafts.sql"),
        include_str!("../migrations/0005_post_lifecycle.sql"),
        include_str!("../migrations/0006_scheduled_posts.sql"),
        include_str!("../migrations/0007_batch.sql"),
        "INSERT INTO site VALUES(1,'Journal');
         INSERT INTO users VALUES(1,'original','fixture');
         INSERT INTO posts(author_id,slug,title,body,excerpt,word_count) VALUES(1,'notes','Old','Old','Old',1);",
        include_str!("../migrations/0008_users.sql"),
        include_str!("../migrations/0009_profiles.sql"),
        "UPDATE users SET email='before@example.test'; CREATE INDEX user_preferences ON posts(slug)"
    ] {sqlx::raw_sql(sql).execute(&pool).await?;}
    pool.close().await;
    let file = dir.path().join("old.db");
    let before = std::fs::read(&file)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(std::fs::read(&file)?, before);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let marker: i32 = sqlx::query_scalar("SELECT version FROM rosetta_rust_schema")
        .fetch_one(&pool)
        .await?;
    assert_eq!(marker, 9);
    sqlx::query("DROP INDEX user_preferences")
        .execute(&pool)
        .await?;
    pool.close().await;
    users::upgraded_preferences(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE user_preferences RENAME COLUMN show_email TO broken")
        .execute(&pool)
        .await?;
    pool.close().await;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[path = "support/titles.rs"]
mod titles;
#[tokio::test]
async fn concurrent_title_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    titles::races(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("race.db").display()
    ))
    .await
}

#[tokio::test]
async fn v10_title_rollback_retry_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&titles::v10(false)).execute(&pool).await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    assert!(
        Database::connect(&url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 11")
    );
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX users_title_id")
        .execute(&pool)
        .await?;
    pool.close().await;
    titles::retry(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DELETE FROM title_clock")
        .execute(&pool)
        .await?;
    pool.close().await;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[path = "support/avatars.rs"]
mod avatars;

#[tokio::test]
async fn avatar_claim_cleanup_and_races() -> Result<()> {
    let dir = tempfile::tempdir()?;
    avatars::changes(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("race.db").display()
    ))
    .await
}

#[tokio::test]
async fn v11_avatar_rollback_retry_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&avatars::v11(false)).execute(&pool).await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    assert!(
        Database::connect(&url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 12")
    );
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX user_avatars_url")
        .execute(&pool)
        .await?;
    pool.close().await;
    avatars::retry(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX user_avatars_url")
        .execute(&pool)
        .await?;
    pool.close().await;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[path = "support/views_upgrade.rs"]
mod views_upgrade;

#[tokio::test]
async fn v13_hot_migration_rollback_retry_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&views_upgrade::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    views_upgrade::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(views_upgrade::REPAIR).execute(&pool).await?;
    pool.close().await;
    views_upgrade::retry(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    pool.close().await;
    Ok(())
}

#[path = "support/covers.rs"]
mod covers;

#[tokio::test]
async fn cover_avatar_atomicity_and_races() -> Result<()> {
    let dir = tempfile::tempdir()?;
    covers::changes(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("race.db").display()
    ))
    .await
}

#[tokio::test]
async fn v12_cover_rollback_retry_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&covers::v12(false)).execute(&pool).await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    assert!(
        Database::connect(&url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 13")
    );
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX user_covers_url")
        .execute(&pool)
        .await?;
    pool.close().await;
    covers::retry(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX user_covers_url")
        .execute(&pool)
        .await?;
    pool.close().await;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[path = "support/byline.rs"]
mod byline;

#[tokio::test]
async fn article_byline_follows_committed_visibility_and_slug_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    byline::visibility(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("byline.db").display()
    ))
    .await
}

#[path = "support/history_upgrade.rs"]
mod history_upgrade;

#[tokio::test]
async fn history_v14_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("history.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&history_upgrade::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    history_upgrade::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(history_upgrade::REPAIR)
        .execute(&pool)
        .await?;
    history_upgrade::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX history_recycled")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/likes_upgrade.rs"]
mod likes_upgrade;

#[tokio::test]
async fn likes_v15_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("likes.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&likes_upgrade::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    likes_upgrade::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(likes_upgrade::REPAIR).execute(&pool).await?;
    likes_upgrade::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX likes_recycled")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/favorites_upgrade.rs"]
mod favorites_upgrade;

#[tokio::test]
async fn favorites_v16_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("favorites.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&favorites_upgrade::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    favorites_upgrade::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(favorites_upgrade::REPAIR)
        .execute(&pool)
        .await?;
    favorites_upgrade::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX favorites_recycled")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn folders_v17_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("favorites.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&favorites_upgrade::folder_fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    favorites_upgrade::fail_folder_upgrade(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql("DROP INDEX favorites_folder")
        .execute(&pool)
        .await?;
    favorites_upgrade::retry_folder_upgrade(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX favorites_folder")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/my_posts.rs"]
mod my_posts;

#[tokio::test]
async fn my_posts_follow_the_original_author_and_creation_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    my_posts::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn my_posts_v18_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("articles.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&my_posts::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    my_posts::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql("DROP INDEX drafts_owner")
        .execute(&pool)
        .await?;
    my_posts::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX posts_owner").execute(&pool).await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/comments.rs"]
mod comments;

#[tokio::test]
async fn comments_follow_the_original_publication_and_moderation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    comments::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn comments_v19_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("articles.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&comments::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    comments::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql("DROP INDEX comments_trash")
        .execute(&pool)
        .await?;
    comments::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX comments_owner")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/moderation.rs"]
mod moderation;

#[tokio::test]
async fn moderation_serializes_decisions_and_invalidates_recycled_forms() -> Result<()> {
    let dir = tempfile::tempdir()?;
    moderation::review(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn moderation_v20_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("articles.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&moderation::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    moderation::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql("DROP INDEX comments_thread")
        .execute(&pool)
        .await?;
    moderation::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("DROP INDEX comments_queue")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/decisions.rs"]
mod decisions;

#[tokio::test]
async fn batch_checks_versions_before_any_write() -> Result<()> {
    let dir = tempfile::tempdir()?;
    decisions::decisions(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn author_delete_checks_ownership_before_version_and_recycles_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    decisions::author_only(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn author_removals_follow_withdrawn_originals_across_slug_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    decisions::author_recycling(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn independent_comments_follow_the_original_article_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    decisions::ownership(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("mine.db").display()
    ))
    .await
}

#[tokio::test]
async fn comment_trash_v21_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("articles.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&decisions::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&file)?;
    decisions::fail(&url).await;
    assert_eq!(before, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql("DROP INDEX comment_trash_expiry")
        .execute(&pool)
        .await?;
    let id = decisions::retry(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&pool)
            .await?,
        schema::latest_version()
    );
    sqlx::query("UPDATE comment_trash SET expires_at='2000-01-01 00:00:00'")
        .execute(&pool)
        .await?;
    decisions::expired(&url, id).await?;
    sqlx::query("DROP INDEX comment_trash_post")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/threads.rs"]
mod threads;

#[tokio::test]
async fn public_tree_orders_full_sibling_sets_independently_of_previews() -> Result<()> {
    threads::public_tree("sqlite::memory:").await
}

#[tokio::test]
async fn public_tree_requires_visible_article_and_root_and_masks_byline() -> Result<()> {
    threads::public_tree_visibility("sqlite::memory:").await
}

#[tokio::test]
async fn replies_share_one_audience_for_previews_counts_and_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    threads::visibility(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("threads.db").display()
    ))
    .await
}

#[tokio::test]
async fn replies_follow_the_original_and_promote_on_author_delete() -> Result<()> {
    let dir = tempfile::tempdir()?;
    threads::recycling(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("threads.db").display()
    ))
    .await
}

#[tokio::test]
async fn replies_respect_batch_snapshot_and_restore_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    threads::batch(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("threads.db").display()
    ))
    .await
}

#[tokio::test]
async fn replies_serialize_with_root_removal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    threads::race(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("threads.db").display()
    ))
    .await
}

#[tokio::test]
async fn replies_v22_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&threads::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let original = std::fs::read(&file)?;
    threads::fail(&url).await;
    assert_eq!(original, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP INDEX comments_roots")
        .execute(&pool)
        .await?;
    threads::retry(&url).await?;
    sqlx::query("DROP INDEX comments_replies")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/comment_likes.rs"]
mod comment_likes;

#[tokio::test]
async fn comment_likes_are_atomic_and_follow_publication_and_review() -> Result<()> {
    let dir = tempfile::tempdir()?;
    comment_likes::counters(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("likes.db").display()
    ))
    .await
}

#[tokio::test]
async fn comment_likes_survive_concurrent_removal_and_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    comment_likes::recycling(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("likes.db").display()
    ))
    .await
}

#[tokio::test]
async fn comment_likes_v23_rollback_retry_restart_and_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&comment_likes::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let original = std::fs::read(&file)?;
    comment_likes::fail(&url).await;
    assert_eq!(original, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(comment_likes::REPAIR).execute(&pool).await?;
    comment_likes::retry(&url).await?;
    assert!(
        sqlx::query("UPDATE comments SET likes_count=-1")
            .execute(&pool)
            .await
            .is_err()
    );
    sqlx::query("ALTER TABLE comment_trash DROP COLUMN likes_count")
        .execute(&pool)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/reactions.rs"]
mod reactions;

#[tokio::test]
async fn reactions_deduplicate_and_count_only_the_current_readers_choices() -> Result<()> {
    let dir = tempfile::tempdir()?;
    reactions::ownership(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reactions.db").display()
    ))
    .await
}

#[tokio::test]
async fn reactions_follow_article_access_and_use_stricter_discussion_forms() -> Result<()> {
    let dir = tempfile::tempdir()?;
    reactions::visibility(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reactions.db").display()
    ))
    .await
}

#[tokio::test]
async fn reactions_survive_recycling_without_reattaching_cancelled_choices() -> Result<()> {
    let dir = tempfile::tempdir()?;
    reactions::recycling(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reactions.db").display()
    ))
    .await
}

#[tokio::test]
async fn reactions_v24_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&reactions::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let original = std::fs::read(&file)?;
    reactions::fail(&url).await;
    assert_eq!(original, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(reactions::REPAIR).execute(&pool).await?;
    reactions::retry(&url).await?;
    sqlx::raw_sql(reactions::DRIFT).execute(&pool).await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/reports.rs"]
mod reports;

#[tokio::test]
async fn reports_serialize_duplicates_and_last_open_decisions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    reports::ownership(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reports.db").display()
    ))
    .await
}

#[tokio::test]
async fn reports_follow_article_access_and_use_stricter_discussion_forms() -> Result<()> {
    let dir = tempfile::tempdir()?;
    reports::visibility(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reports.db").display()
    ))
    .await
}

#[tokio::test]
async fn reports_survive_recycling_with_history_and_flags() -> Result<()> {
    let dir = tempfile::tempdir()?;
    reports::recycling(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reports.db").display()
    ))
    .await
}

#[tokio::test]
async fn reports_v25_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&reports::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let original = std::fs::read(&file)?;
    reports::fail(&url).await;
    assert_eq!(original, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(reports::REPAIR).execute(&pool).await?;
    reports::retry(&url).await?;
    sqlx::raw_sql(reports::AGE).execute(&pool).await?;
    reports::aged(&url).await?;
    sqlx::raw_sql(reports::CLEAR_FLAG).execute(&pool).await?;
    assert!(Database::connect(&url).await.is_err());
    sqlx::raw_sql(reports::RESTORE_FLAG).execute(&pool).await?;
    Database::connect(&url).await?;
    sqlx::raw_sql(reports::DRIFT).execute(&pool).await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/guests.rs"]
mod guests;

#[tokio::test]
async fn guest_concurrency_archive_moderation_and_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    guests::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("guests.db").display()
    ))
    .await
}

#[tokio::test]
async fn guests_v26_rollback_retry_restart_and_index_validation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("upgrade.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&guests::fixture(false))
        .execute(&pool)
        .await?;
    pool.close().await;
    let original = std::fs::read(&file)?;
    guests::fail(&url).await;
    assert_eq!(original, std::fs::read(&file)?);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(guests::REPAIR).execute(&pool).await?;
    reports::retry(&url).await?;
    sqlx::raw_sql(guests::DRIFT).execute(&pool).await?;
    assert!(Database::connect(&url).await.is_err());
    pool.close().await;
    Ok(())
}

#[path = "support/notifications.rs"]
mod notifications;

#[tokio::test]
async fn notifications_follow_visibility_edits_and_recycling() -> Result<()> {
    let dir = tempfile::tempdir()?;
    notifications::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("inbox.db").display()
    ))
    .await
}

#[tokio::test]
async fn notifications_upgrade_v27_without_notifying_historical_comments() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("upgrade.db").display()
    );
    let conn = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&notifications::v27(false))
        .execute(&conn)
        .await?;
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments")
        .fetch_one(&conn)
        .await?;
    assert!(before > 0);
    let db = Database::connect(&url).await?;
    let state:(i32,i64,i64)=sqlx::query_as("SELECT version,(SELECT COUNT(*) FROM comments),(SELECT COUNT(*) FROM notifications) FROM rosetta_rust_schema").fetch_one(&conn).await?;
    assert_eq!(state, (schema::latest_version(), before, 0));
    drop(db);
    sqlx::query("DROP INDEX notifications_live")
        .execute(&conn)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[path = "support/messages.rs"]
mod messages;

#[tokio::test]
async fn messages_participants_history_and_ranking() -> Result<()> {
    let dir = tempfile::tempdir()?;
    messages::lifecycle(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("inbox.db").display()
    ))
    .await
}

#[tokio::test]
async fn messages_upgrade_v28_preserves_prior_tables() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("messages.db").display()
    );
    let conn = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&messages::v28(false)).execute(&conn).await?;
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments")
        .fetch_one(&conn)
        .await?;
    assert!(before > 0);
    let db = Database::connect(&url).await?;
    let after: (i32, i64, i64) = sqlx::query_as(
        "SELECT version,(SELECT COUNT(*) FROM comments),(SELECT COUNT(*) FROM private_messages)
         FROM rosetta_rust_schema",
    )
    .fetch_one(&conn)
    .await?;
    assert_eq!(after, (schema::latest_version(), before, 0));
    drop(db);
    sqlx::query("DROP INDEX messages_unread")
        .execute(&conn)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[tokio::test]
async fn messages_identical_timestamps_stay_in_their_own_conversation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("tied.db").display());
    let (db, owner, author, reader) = threads::site(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query(
        "INSERT INTO private_messages(sender_id,recipient_id,content,created_at)
        VALUES ($1,$2,'first',$4),($2,$1,'second',$4),($2,$3,'unrelated',$4),($3,$1,'third',$4)",
    )
    .bind(owner.id)
    .bind(author.id)
    .bind(reader.id)
    .bind("2026-01-01T00:00:00.000000000Z")
    .execute(&pool)
    .await?;
    let page = db.conversations(&owner, 1, 20).await?;
    assert_eq!(page.total, 2);
    let summaries: Vec<_> = page
        .items
        .iter()
        .map(|c| (c.user.id, c.last_message.content.as_str(), c.unread_count))
        .collect();
    assert_eq!(
        summaries,
        [(reader.id, "third", 1), (author.id, "second", 1)]
    );
    let thread = db
        .conversation(&owner, author.id, 1, 20, true)
        .await?
        .unwrap();
    let text: Vec<_> = thread
        .messages
        .items
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(text, ["first", "second"]);
    assert_eq!(db.unread_messages(&owner).await?, 1);
    assert_eq!(db.unread_messages(&reader).await?, 1);
    Ok(())
}

#[tokio::test]
async fn series_upgrade_v29_preserves_articles_and_checks_indexes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("upgrade.db").display()
    );
    let conn = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&messages::v28(false)).execute(&conn).await?;
    sqlx::raw_sql(include_str!(
        "../migrations/sqlite/0029_private_messages.sql"
    ))
    .execute(&conn)
    .await?;
    let before: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id,slug,title FROM posts ORDER BY id")
            .fetch_all(&conn)
            .await?;
    assert!(!before.is_empty());
    let db = Database::connect(&url).await?;
    assert!(db.series_list(false).await?.is_empty());
    let after: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id,slug,title FROM posts WHERE series_id IS NULL AND series_order=0 ORDER BY id",
    )
    .fetch_all(&conn)
    .await?;
    assert_eq!(before, after);
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&conn)
            .await?,
        schema::latest_version()
    );
    drop(db);
    drop(Database::connect(&url).await?);
    sqlx::query("DROP INDEX posts_series")
        .execute(&conn)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[tokio::test]
async fn seo_upgrade_v30_preserves_articles_and_settings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("seo.db").display());
    let conn = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(&messages::v30(false)).execute(&conn).await?;
    let posts = "SELECT id, slug FROM posts ORDER BY id";
    let before: Vec<(i64, String)> = sqlx::query_as(posts).fetch_all(&conn).await?;
    assert!(!before.is_empty());
    let db = Database::connect(&url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&conn)
            .await?,
        schema::latest_version()
    );
    assert!(db.seo_settings().await?.is_empty());
    let mut fields = std::collections::BTreeMap::from([("SEO_TITLE".into(), "Title".into())]);
    db.save_seo_settings(&fields).await?;
    fields.insert("SEO_TITLE".into(), "新标题".into());
    fields.insert("SEO_DESCRIPTION".into(), "".into());
    db.save_seo_settings(&fields).await?;
    drop(db);
    let db = Database::connect(&url).await?;
    assert_eq!(
        db.seo_settings()
            .await?
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>(),
        fields
    );
    let after: Vec<(i64, String)> = sqlx::query_as(posts).fetch_all(&conn).await?;
    assert_eq!(before, after);
    drop(db);
    sqlx::query("ALTER TABLE seo_settings ADD COLUMN extra TEXT")
        .execute(&conn)
        .await?;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
}

#[path = "support/pages.rs"]
mod pages;

#[tokio::test]
async fn content_model_upgrade_v36() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("v59.db").display());
    pages::upgrade(&url, false).await
}

#[path = "support/interaction.rs"]
mod interaction;

#[tokio::test]
async fn interaction_upgrade_v34() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("v57.db").display());
    interaction::upgrade(&url, false).await
}

#[path = "support/announcements.rs"]
mod announcements;

#[tokio::test]
async fn announcements_and_hero_upgrade_v33() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("entries.db").display()
    );
    announcements::upgrade(&url, false).await
}

#[path = "support/media.rs"]
mod media;

#[tokio::test]
async fn media_upgrade_v31_rolls_back_retries_and_reopens() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("media.db").display()
    );
    media::upgrade(&url, false).await
}

#[path = "support/gallery.rs"]
mod gallery;

#[tokio::test]
async fn gallery_upgrade_v32_rolls_back_retries_and_reopens() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("gallery.db").display()
    );
    gallery::upgrade(&url, false).await
}
