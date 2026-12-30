use anyhow::Result;
use rosetta_database::{
    Database,
    gallery::{AlbumFields, PhotoFields},
};
use sqlx::Connection;

pub async fn upgrade(url: &str, pg: bool) -> Result<()> {
    let media = if pg {
        include_str!("../../migrations/postgres/0032_media.sql")
    } else {
        include_str!("../../migrations/sqlite/0032_media.sql")
    };
    let fixture = format!(
        "{} {} {media} CREATE INDEX photos_order ON media(filename);",
        super::messages::v30(pg),
        include_str!("../../migrations/0031_seo_settings.sql")
    );
    macro_rules! verify {
        ($conn:expr,$absent:literal) => {{
            let mut conn=$conn;
            sqlx::raw_sql(&fixture).execute(&mut conn).await?;
            sqlx::query("INSERT INTO media(storage_name,filename,file_type,mime_type,file_size,content,sizes)
             VALUES('image.png','image.png','image','image/png',3,$1,$2)")
             .bind(&b"png"[..]).bind(r#"{"thumbnail":{},"medium":{"url":"/media/uploads/thumb.png"}}"#)
             .execute(&mut conn).await?;
            let marker="SELECT version FROM rosetta_rust_schema";
            assert!(Database::connect(url).await.is_err());
            assert_eq!(sqlx::query_scalar::<_,i32>(marker).fetch_one(&mut conn).await?,32);
            assert!(sqlx::query_scalar::<_,bool>($absent).fetch_one(&mut conn).await?);
            sqlx::query("DROP INDEX photos_order").execute(&mut conn).await?;
            round_trip(url).await?;
            assert_eq!(sqlx::query_scalar::<_,i32>(marker).fetch_one(&mut conn).await?,crate::schema::latest_version());
            sqlx::query("DROP INDEX photos_order").execute(&mut conn).await?;
            assert!(Database::connect(url).await.is_err());
        }};
    }
    if pg {
        verify!(
            sqlx::PgConnection::connect(url).await?,
            "SELECT to_regclass('albums') IS NULL AND to_regclass('photos') IS NULL"
        );
    } else {
        verify!(
            sqlx::SqliteConnection::connect(url).await?,
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name IN ('albums','photos'))"
        );
    }
    Ok(())
}

async fn round_trip(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    assert_eq!(
        db.media_blob("uploads", "image.png")
            .await?
            .unwrap()
            .content,
        b"png"
    );
    let album = |visible, cover| AlbumFields {
        title: "Synthetic",
        description: None,
        cover,
        sort_order: 0,
        is_published: visible,
    };
    let a = db.save_album(None, 1, album(true, None)).await?.unwrap();
    let b = db
        .save_album(None, 1, album(false, Some("/api/media/uploads/image.png")))
        .await?
        .unwrap();
    assert!(!db.delete_media(1).await?);
    db.save_album(Some(b), 1, album(false, None)).await?;
    assert_eq!(db.albums(2, 1, None).await?.total_pages, 2);
    assert_eq!(db.albums(1, 12, Some(true)).await?.items[0].id, a);
    assert!(db.album(b, true).await?.is_none());
    let photo = |album_id, sort_order, url| PhotoFields {
        album_id,
        sort_order,
        url,
        title: None,
        description: None,
    };
    let image = "/media/uploads/image.png";
    let first = db.save_photo(None, photo(a, 2, image)).await?.unwrap();
    let other = db
        .save_photo(None, photo(a, 1, "/media/uploads/new.png"))
        .await?
        .unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    assert!(!db.delete_media(1).await?);
    let public = db.album(a, true).await?.unwrap();
    assert_eq!(public.photo_count, 2);
    assert_eq!(public.cover.as_deref(), Some("/media/uploads/new.png"));
    assert!(db.album(a, false).await?.unwrap().cover.is_none());
    let items = db.public_photos(a).await?;
    assert_eq!((items[0].id, items[1].id), (other, first));
    assert_eq!(
        items[1].thumbnail_url.as_deref(),
        Some("/media/uploads/thumb.png")
    );
    assert_eq!(db.album_photos(&public, 2, 1).await?.items[0].id, first);
    assert_eq!(
        db.save_photo(Some(first), photo(999, 0, image)).await?,
        None
    );
    assert_eq!(db.photo(first).await?.unwrap().album_id, a);
    db.save_photo(Some(first), photo(b, 0, image)).await?;
    assert!(db.public_photos(b).await?.is_empty());
    assert_eq!(db.album(a, true).await?.unwrap().photo_count, 1);
    assert_eq!(db.album(b, false).await?.unwrap().photo_count, 1);
    let mut selection = vec![999; 501];
    selection.extend([other, first, first]);
    assert_eq!(db.delete_photos(&selection).await?, [first, other]);
    for id in [a, b] {
        assert_eq!(db.album(id, false).await?.unwrap().photo_count, 0);
    }
    let last = db.save_photo(None, photo(b, 0, image)).await?.unwrap();
    assert!(db.delete_album(b).await?);
    assert!(db.photo(last).await?.is_none());
    assert!(db.delete_media(1).await?);
    Ok(())
}
