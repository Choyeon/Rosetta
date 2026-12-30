#[path = "support/scheduling.rs"]
mod scheduling;

use anyhow::Result;
use rosetta_database::Database;

#[tokio::test]
async fn competing_timers_commit_one_release_and_one_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("race.db").display());
    let db = Database::connect(&url).await?;
    db.install("Journal", "owner", "test-hash").await?;
    scheduling::race(&db).await
}

#[tokio::test]
async fn editing_and_lifecycle_transitions_revoke_approval() -> Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Journal", "owner", "test-hash").await?;
    scheduling::revoke(&db).await
}
