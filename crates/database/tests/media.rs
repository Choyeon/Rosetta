use anyhow::Result;
use rosetta_database::{Database, NewMedia};

fn new_media<'a>(name: &'a str, bytes: &'a [u8]) -> NewMedia<'a> {
    NewMedia {
        category: "uploads",
        storage_name: name,
        filename: name,
        file_type: "image",
        mime_type: "image/png",
        file_size: bytes.len() as i64,
        title: Some("Synthetic"),
        alt_text: None,
        description: None,
        width: Some(2),
        height: Some(3),
        sizes: None,
        content: bytes,
        uploaded_by_id: None,
    }
}

#[tokio::test]
async fn media_records_round_trip_and_duplicate_insert_does_not_change_stats() -> Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let bytes = b"synthetic-png";
    let id = db.insert_media(new_media("r3-one.png", bytes)).await?;
    let page = db
        .list_media(1, 20, Some("image"), Some("Synthetic"), "filename", true)
        .await?;
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, id);
    assert!(page.items[0].uploaded_by_username.is_none());
    assert_eq!(
        db.media_blob("uploads", "r3-one.png")
            .await?
            .unwrap()
            .content,
        bytes
    );

    let stats = db.media_stats().await?;
    assert_eq!(stats.total_count, 1);
    assert_eq!(stats.total_size, bytes.len() as i64);
    assert_eq!(stats.type_stats["image"].count, 1);

    assert!(
        db.update_media(id, Some("Changed"), Some("Alt"), None)
            .await?
    );
    assert_eq!(
        db.media(id).await?.unwrap().title.as_deref(),
        Some("Changed")
    );
    assert!(
        db.insert_media(new_media("r3-one.png", b"other-bytes"))
            .await
            .is_err()
    );
    assert_eq!(db.media_stats().await?.total_count, 1);
    assert!(db.delete_media(id).await?);
    assert!(!db.delete_media(id).await?);
    assert_eq!(db.media_stats().await?.total_count, 0);
    Ok(())
}

#[tokio::test]
async fn malformed_media_layout_is_rejected_without_mutating_the_database() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("media-layout.db");
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let db = Database::connect(&url).await?;
    drop(db);
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE media RENAME COLUMN storage_name TO broken_name")
        .execute(&pool)
        .await?;
    pool.close().await;
    let before = std::fs::read(&path)?;
    assert!(Database::connect(&url).await.is_err());
    assert_eq!(before, std::fs::read(&path)?);
    Ok(())
}
