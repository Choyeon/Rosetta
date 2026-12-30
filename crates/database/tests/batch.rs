#[path = "support/batch.rs"]
mod batch;

use anyhow::Result;
use rosetta_database::Database;

#[tokio::test]
async fn batch_rolls_back_after_partial_write_and_races_only_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Database::connect(&format!(
        "sqlite://{}",
        dir.path().join("batch.db").display()
    ))
    .await?;
    db.install("Journal", "owner", "test-hash").await?;
    batch::rollback(&db).await
}

#[tokio::test]
async fn batch_publish_preserves_schedules_on_conflict() -> Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Journal", "owner", "test-hash").await?;
    batch::scheduled(&db).await
}
