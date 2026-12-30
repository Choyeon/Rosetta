use anyhow::Result;
use rosetta_database::{Database, NewMedia};
use sqlx::Connection;

pub async fn upgrade(url: &str, pg: bool) -> Result<()> {
    // The conflicting second index fails after both the media table and first
    // index have been created. A successful retry must not see either object.
    let fixture = format!(
        "{} {} INSERT INTO seo_settings VALUES ('SEO_TITLE','v31');
         CREATE INDEX media_type ON seo_settings(value);",
        super::messages::v30(pg),
        include_str!("../../migrations/0031_seo_settings.sql"),
    );
    macro_rules! check {
        ($connection:expr, $absent:literal) => {{
            let mut conn = $connection;
            sqlx::raw_sql(&fixture).execute(&mut conn).await?;
            let rows = "SELECT id,slug FROM posts ORDER BY id";
            let before: Vec<(i64, String)> = sqlx::query_as(rows).fetch_all(&mut conn).await?;
            assert!(!before.is_empty());
            let version = "SELECT version FROM rosetta_rust_schema";
            assert_eq!(
                sqlx::query_scalar::<_, i32>(version)
                    .fetch_one(&mut conn)
                    .await?,
                31
            );
            assert!(Database::connect(url).await.is_err());
            assert_eq!(
                sqlx::query_scalar::<_, i32>(version)
                    .fetch_one(&mut conn)
                    .await?,
                31
            );
            assert!(
                sqlx::query_scalar::<_, bool>($absent)
                    .fetch_one(&mut conn)
                    .await?
            );
            sqlx::query("DROP INDEX media_type")
                .execute(&mut conn)
                .await?;
            round_trip(url).await?;
            assert_eq!(
                sqlx::query_scalar::<_, i32>(version)
                    .fetch_one(&mut conn)
                    .await?,
                crate::schema::latest_version()
            );
            assert_eq!(
                sqlx::query_as::<_, (i64, String)>(rows)
                    .fetch_all(&mut conn)
                    .await?,
                before
            );
            sqlx::query("DROP INDEX media_created")
                .execute(&mut conn)
                .await?;
            assert!(Database::connect(url).await.is_err());
        }};
    }
    if pg {
        check!(
            sqlx::PgConnection::connect(url).await?,
            "SELECT to_regclass('media') IS NULL AND to_regclass('media_created') IS NULL"
        );
    } else {
        check!(
            sqlx::SqliteConnection::connect(url).await?,
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name IN ('media','media_created'))"
        );
    }
    Ok(())
}

async fn round_trip(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    assert_eq!(
        db.seo_settings().await?,
        [("SEO_TITLE".into(), "v31".into())]
    );
    assert_eq!(db.media_stats().await?.total_size, 0);
    let input = NewMedia {
        category: "uploads",
        storage_name: "first.png",
        filename: "sample.png",
        file_type: "image",
        mime_type: "image/png",
        content: b"synthetic",
        file_size: 9,
        uploaded_by_id: Some(1),
        ..Default::default()
    };
    let id = db.insert_media(input.clone()).await?;
    assert!(db.insert_media(input.clone()).await.is_err());
    assert!(
        db.insert_media(NewMedia {
            storage_name: "negative.png",
            file_size: -1,
            ..input.clone()
        })
        .await
        .is_err()
    );
    let other = db
        .insert_media(NewMedia {
            storage_name: "second.png",
            filename: "test.png",
            ..input
        })
        .await?;
    assert!(db.update_media(id, Some("Updated"), None, None).await?);
    drop(db);
    let db = Database::connect(url).await?;
    let stats = db.media_stats().await?;
    assert_eq!((stats.total_count, stats.total_size), (2, 18));
    assert_eq!(stats.type_stats["image"].size, 18);
    let page = db.list_media(2, 1, None, None, "filename", true).await?;
    assert_eq!(
        (page.total, page.total_pages, page.items[0].id),
        (2, 2, other)
    );
    let page = db
        .list_media(1, 2, Some("image"), Some("updated"), "file_size", false)
        .await?;
    assert_eq!((page.total, page.items[0].id), (1, id));
    assert!(page.items[0].uploaded_by_username.is_some());
    assert_eq!(
        db.media_at_path("uploads", "first.png").await?.unwrap().id,
        id
    );
    assert_eq!(
        db.media_blob("uploads", "first.png")
            .await?
            .unwrap()
            .content,
        b"synthetic"
    );
    let mut config = std::collections::BTreeMap::from([(
        "SEO_DEFAULT_IMAGE".into(),
        "/media/uploads/first.png".into(),
    )]);
    db.save_seo_settings(&config).await?;
    assert!(!db.delete_media(id).await?);
    assert_eq!(db.delete_media_batch(&[id, other]).await?, 1);
    assert_eq!(db.existing_media_ids(&[id, other]).await?, [id]);
    config.insert("SEO_DEFAULT_IMAGE".into(), String::new());
    db.save_seo_settings(&config).await?;
    assert!(db.delete_media(id).await?);
    assert!(db.media(other).await?.is_none());
    assert_eq!(db.media_stats().await?.total_count, 0);
    Ok(())
}
