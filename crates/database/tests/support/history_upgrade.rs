use anyhow::Result;
use rosetta_database::{Database, ReadingTarget};

pub fn fixture(pg: bool) -> String {
    [super::titles::base_v10(pg).as_str(),
     include_str!("../../migrations/0011_titles.sql"),
     include_str!("../../migrations/0012_avatars.sql"),
     include_str!("../../migrations/0013_covers.sql"),
     include_str!("../../migrations/0014_post_views.sql"),
     "INSERT INTO posts(author_id,slug,title,body,excerpt,word_count,views)
      VALUES(1,'past','First','Text','Text',1,517);
      DROP TABLE rosetta_rust_schema;
      CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY,version INTEGER NOT NULL CHECK(version=14));
      INSERT INTO rosetta_rust_schema VALUES (1,14);"
    ].join("\n")
}

pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,14);";

pub async fn fail(url: &str) {
    let err = Database::connect(url).await.err().unwrap();
    assert!(err.to_string().contains("migration 15"));
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let user = db.user(1).await?.unwrap();
    assert_eq!(db.reading_history(&user, 1, 20).await?.total, 0);
    assert!(db.record_reading(&user, ReadingTarget::Id(1)).await?);
    drop(db);
    let db = Database::connect(url).await?;
    let page = db.reading_history(&user, 1, 20).await?;
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].views, 517);
    Ok(())
}
