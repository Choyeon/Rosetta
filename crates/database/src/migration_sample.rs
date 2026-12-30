//! Per-job SQLite rehearsal. Never accept connection strings, SQL or rows
//! from the request. Both databases disappear when their connections drop.
use anyhow::{Result, ensure};
use sqlx::{Connection, SqliteConnection};

pub async fn run(dry_run: bool, skip_schema: bool) -> Result<usize> {
    let mut source = SqliteConnection::connect("sqlite::memory:").await?;
    let schema = "CREATE TABLE samples (id INTEGER PRIMARY KEY, label TEXT NOT NULL)";
    sqlx::query(schema).execute(&mut source).await?;
    sqlx::query(
        "WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<64)
        INSERT INTO samples SELECT i,'sample-'||i FROM seq",
    )
    .execute(&mut source)
    .await?;
    let rows = sqlx::query_as::<_, (i64, String)>("SELECT id,label FROM samples ORDER BY id")
        .fetch_all(&mut source)
        .await?;
    if dry_run {
        return Ok(rows.len());
    }
    let mut target = SqliteConnection::connect("sqlite::memory:").await?;
    if !skip_schema {
        sqlx::query(schema).execute(&mut target).await?;
    }
    let mut tx = target.begin().await?;
    for (id, label) in &rows {
        sqlx::query("INSERT INTO samples(id,label) VALUES ($1,$2)")
            .bind(id)
            .bind(label)
            .execute(&mut *tx)
            .await?;
    }
    let copied = sqlx::query_as::<_, (i64, String)>("SELECT id,label FROM samples ORDER BY id")
        .fetch_all(&mut *tx)
        .await?;
    ensure!(copied == rows, "synthetic verification failed");
    tx.commit().await?;
    Ok(copied.len())
}
