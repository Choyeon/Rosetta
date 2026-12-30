use anyhow::Result;
use rosetta_database::{Database, FavoriteAction, FavoriteChange, ReadingTarget};

pub fn fixture(pg: bool) -> String {
    [super::likes_upgrade::fixture(pg).as_str(),super::likes_upgrade::REPAIR,
        include_str!("../../migrations/0016_post_likes.sql"),
        "INSERT INTO post_likes(user_id,post_id) VALUES (1,1);
         DROP TABLE rosetta_rust_schema;
         CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY,version INTEGER NOT NULL CHECK(version=16));
         INSERT INTO rosetta_rust_schema VALUES(1,16);"].join("\n")
}

pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,16);";

pub async fn fail(url: &str) {
    let err = Database::connect(url).await.err().unwrap();
    assert!(err.to_string().contains("migration 17"));
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let reader = db.user(1).await?.unwrap();
    assert_eq!(db.favorites(&reader, 1, 20, None).await?.total, 0);
    assert_eq!(
        db.change_favorite(
            &reader,
            ReadingTarget::Id(1),
            FavoriteAction::Add {
                note: Some("saved"),
                folder_id: None
            }
        )
        .await?,
        FavoriteChange::Added
    );
    let id = db.favorite_ids(&reader, &[1]).await?[&1];
    drop(db);
    let db = Database::connect(url).await?;
    let page = db.favorites(&reader, 1, 20, None).await?;
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, id);
    assert_eq!(page.items[0].note.as_deref(), Some("saved"));
    assert_eq!(
        db.liked_posts(&reader, 1, 20).await?.items[0].likes_count,
        1
    );
    assert_eq!(
        db.reading_history(&reader, 1, 20).await?.items[0].views,
        517
    );
    Ok(())
}

pub fn folder_fixture(pg: bool) -> String {
    let favorites = if pg {
        include_str!("../../migrations/postgres/0017_favorites.sql")
    } else {
        include_str!("../../migrations/sqlite/0017_favorites.sql")
    };
    [fixture(pg).as_str(), REPAIR, favorites,
        "INSERT INTO favorites(user_id,post_id,created_at,note) VALUES(1,1,'2026-01-01T00:00:00Z','keep');
         CREATE INDEX favorites_folder ON posts(title);"].join("\n")
}

pub async fn fail_folder_upgrade(url: &str) {
    let err = Database::connect(url).await.err().unwrap();
    assert!(err.to_string().contains("migration 18"));
}

pub async fn retry_folder_upgrade(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let u = db.user(1).await?.unwrap();
    let page = db.favorites(&u, 1, 20, None).await?;
    let original = &page.items[0];
    assert_eq!(original.folder_id, None);
    assert_eq!(original.note.as_deref(), Some("keep"));
    let folder = db
        .create_favorite_folder(&u, "保存", None, false)
        .await?
        .unwrap();
    assert_eq!(
        db.update_favorite_by_id(&u, original.id, Some(folder), None)
            .await?,
        rosetta_database::Filing::Saved(())
    );
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.favorite_folders(&u).await?[0].count, 1);
    let saved = &db.favorites(&u, 1, 20, Some(folder)).await?.items[0];
    assert_eq!(saved.id, original.id);
    assert_eq!(saved.note, original.note);
    assert_eq!(saved.created_at, original.created_at);
    assert_eq!(saved.folder_id, Some(folder));
    Ok(())
}
