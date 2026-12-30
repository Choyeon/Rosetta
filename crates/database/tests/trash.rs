//! SQLite lifecycle tests, including failed transactions on the last statement.

#[path = "support/lifecycle.rs"]
mod lifecycle;

use anyhow::Result;
use rosetta_database::Database;
use sqlx::SqlitePool;

async fn installed(url: &str) -> Result<Database> {
    let db = Database::connect(url).await?;
    db.install("Journal", "owner", "test-hash").await?;
    Ok(db)
}

#[tokio::test]
async fn withdrawal_hides_every_public_projection_until_republication() -> Result<()> {
    lifecycle::withdrawal(&installed("sqlite::memory:").await?).await
}

#[tokio::test]
async fn separate_working_copy_and_history_survive_both_transitions() -> Result<()> {
    lifecycle::pending_edits(&installed("sqlite::memory:").await?).await
}

#[tokio::test]
async fn same_slug_snapshots_and_permanent_removal_are_independent() -> Result<()> {
    lifecycle::reuse(&installed("sqlite::memory:").await?).await
}

#[tokio::test]
async fn competing_claims_restore_or_reuse_an_address_only_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("compete.db").display());
    lifecycle::conflicting_writes(&installed(&url).await?).await
}

#[tokio::test]
async fn failed_move_and_restore_roll_back_all_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("fail.db").display());
    let db = installed(&url).await?;
    let pool = SqlitePool::connect(&url).await?;
    assert!(db.publish("one", "One", "Body").await?);
    assert!(db.update("one", "Two", "Revised").await?);
    let initial = db.post("one").await?.unwrap();
    sqlx::raw_sql(
        "CREATE TRIGGER fail_move BEFORE DELETE ON posts BEGIN SELECT RAISE(ABORT, 'test'); END;",
    )
    .execute(&pool)
    .await?;
    assert!(db.trash_post("one", None).await.is_err());
    assert_eq!(db.trash_count().await?, 0);
    assert_eq!(db.revisions("one", 20, 0).await?.len(), 1);
    assert_eq!(
        db.post("one").await?.unwrap().generation,
        initial.generation
    );
    sqlx::raw_sql(
        "DROP TRIGGER fail_move;
         CREATE TRIGGER fail_restore BEFORE DELETE ON post_trash BEGIN SELECT RAISE(ABORT, 'test'); END;",
    ).execute(&pool).await?;
    let id = db.trash_post("one", None).await?.unwrap();
    assert!(db.restore_trash(id).await.is_err());
    assert_eq!(db.post_count().await?, 0);
    assert_eq!(db.trash_count().await?, 1);
    sqlx::query("DROP TRIGGER fail_restore")
        .execute(&pool)
        .await?;
    assert!(db.restore_trash(id).await?.is_some());
    assert_eq!(db.post("one").await?.unwrap().body, initial.body);
    assert_eq!(db.revisions("one", 20, 0).await?.len(), 1);
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn only_expired_snapshots_and_their_histories_are_pruned() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("expiry.db").display());
    let db = installed(&url).await?;
    let pool = SqlitePool::connect(&url).await?;
    for slug in ["old", "recent"] {
        assert!(db.publish(slug, "One", "Body").await?);
        assert!(db.update(slug, "Two", "New").await?);
        assert!(db.delete(slug).await?);
    }
    let entries = db.trash(2, 0).await?;
    let old = entries[1].id;
    let retention: bool = sqlx::query_scalar(
        "SELECT COUNT(*) = 2 FROM post_trash WHERE expires_at = datetime(deleted_at, '+30 days')",
    )
    .fetch_one(&pool)
    .await?;
    assert!(retention);
    sqlx::query("UPDATE post_trash SET expires_at = CURRENT_TIMESTAMP WHERE id = $1")
        .bind(old)
        .execute(&pool)
        .await?;
    assert_eq!(db.restore_trash(old).await?, None);
    assert_eq!(db.trash_count().await?, 1);
    assert_eq!(db.trash(5, 0).await?.len(), 1);
    assert!(!db.purge_trash(old).await?);
    assert_eq!(db.empty_trash(old).await?, 0);
    assert_eq!(db.prune_trash().await?, 1);
    assert_eq!(db.prune_trash().await?, 0);
    let ids: Vec<i64> = sqlx::query_scalar("SELECT trash_id FROM trash_revisions")
        .fetch_all(&pool)
        .await?;
    assert_eq!(ids, [entries[0].id]);
    pool.close().await;
    Ok(())
}
