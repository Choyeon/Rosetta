use anyhow::Result;
use rosetta_database::{Database, Review, Role, guestbook::*};
use sqlx::Connection;
use std::{fs, path::Path};

fn schema_40(driver: &str) -> Result<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files = Vec::new();
    for dir in [root.clone(), root.join(driver)] {
        for file in fs::read_dir(dir)? {
            let path = file?.path();
            if path.extension().is_some_and(|ext| ext == "sql") {
                let name = path.file_name().unwrap().to_str().unwrap();
                if &name[..4] <= "0040" {
                    files.push((name.to_owned(), path));
                }
            }
        }
    }
    files.sort();
    assert_eq!(files.len(), 37);
    let mut sql = String::new();
    for (_, path) in files {
        sql.push_str(&fs::read_to_string(path)?);
        sql.push('\n');
    }
    Ok(sql)
}

async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Synthetic", "owner", "synthetic").await?;
    let admin = db.user(1).await?.unwrap();
    let reader = db
        .create_user("reader", "synthetic", Role::Subscriber, true)
        .await?
        .unwrap();
    let new = || Submission {
        user: Some(&reader),
        name: "Reader",
        email: Some("hidden@example.test"),
        website: None,
        source: "auto",
        peer: [127, 0, 0, 1].into(),
        content: "sample",
        review: Review::Required,
    };
    let (a, b) = tokio::join!(db.post_guestbook(new()), db.post_guestbook(new()));
    let (a, b) = (a?, b?);
    assert_ne!(a.is_some(), b.is_some());
    let row = a.or(b).unwrap();
    let id = row.id;
    let selected = [id];
    assert!(db.like_guestbook(id).await?.is_none());
    let filter = || Filter {
        status: Some("all"),
        include_trashed: true,
        keyword: Some("hidden@"),
    };
    assert_eq!(db.guestbook(None, filter(), 12, 0).await?.1, 0);
    assert_eq!(
        db.guestbook(Some(&reader), Filter::default(), 12, 0)
            .await?
            .1,
        1
    );
    assert_eq!(db.guestbook(Some(&admin), filter(), 12, 0).await?.1, 1);
    assert!(!serde_json::to_string(&row)?.contains("hidden@"));
    assert!(
        db.moderate_guestbook(&reader, &selected, Action::Delete, true)
            .await
            .is_err()
    );
    assert_eq!(
        db.moderate_guestbook(&admin, &[id, id, 999], Action::Approve, false)
            .await?
            .processed,
        1
    );
    let (x, y) = tokio::join!(db.like_guestbook(id), db.like_guestbook(id));
    let mut counts = [x?, y?];
    counts.sort();
    assert_eq!(counts, [Some(1), Some(2)]);
    for action in [Action::Pin, Action::Feature, Action::Trash] {
        db.moderate_guestbook(&admin, &selected, action, false)
            .await?;
    }
    assert!(db.like_guestbook(id).await?.is_none());
    assert!(db.post_guestbook(new()).await?.is_none());
    assert_eq!(db.guestbook(Some(&reader), filter(), 12, 0).await?.1, 0);
    assert_eq!(
        db.guestbook(
            Some(&admin),
            Filter {
                status: Some("trashed"),
                ..Default::default()
            },
            12,
            0
        )
        .await?
        .1,
        1
    );
    db.moderate_guestbook(&admin, &selected, Action::Restore, false)
        .await?;
    let db = Database::connect(url).await?;
    let rows = db.guestbook(None, Filter::default(), 12, 0).await?.0;
    assert!(rows[0].is_pinned && rows[0].is_featured);
    assert_eq!(rows[0].likes_count, 2);
    Ok(())
}

macro_rules! upgrade {
    ($url:expr,$conn:ty,$driver:literal) => {{
        let url = $url;
        let mut conn = <$conn>::connect(url).await?;
        sqlx::raw_sql(&schema_40($driver)?)
            .execute(&mut conn)
            .await?;
        let marker = "SELECT version FROM rosetta_rust_schema";
        sqlx::query("CREATE INDEX guestbook_history ON users(id)")
            .execute(&mut conn)
            .await?;
        assert!(
            Database::connect(url)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("migration 41")
        );
        assert_eq!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_one(&mut conn)
                .await?,
            40
        );
        sqlx::query("DROP INDEX guestbook_history")
            .execute(&mut conn)
            .await?;
        lifecycle(url).await?;
        assert!(
            sqlx::query_scalar::<_, i32>(marker)
                .fetch_one(&mut conn)
                .await?
                >= 41
        );
        let audit = "SELECT count(*) FROM guestbook_audit WHERE actor_id=1 AND entry_id=1";
        assert_eq!(
            sqlx::query_scalar::<_, i64>(audit)
                .fetch_one(&mut conn)
                .await?,
            5
        );
        let db = Database::connect(url).await?;
        let actor = db.user(1).await?.unwrap();
        sqlx::query("CREATE UNIQUE INDEX audit_collision ON guestbook_audit(entry_id,action)")
            .execute(&mut conn)
            .await?;
        assert!(
            db.moderate_guestbook(&actor, &[1], Action::Trash, false)
                .await
                .is_err()
        );
        assert_eq!(db.guestbook(None, Filter::default(), 12, 0).await?.1, 1);
        db.moderate_guestbook(&actor, &[1], Action::Delete, true)
            .await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>(audit)
                .fetch_one(&mut conn)
                .await?,
            6
        );
        sqlx::query("DROP INDEX guestbook_network")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(url).await.is_err());
    }};
}

#[tokio::test]
async fn guestbook_sqlite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("book.db").display());
    upgrade!(&url, sqlx::SqliteConnection, "sqlite");
    Ok(())
}

#[tokio::test]
#[ignore = "Disposable v64 PostgreSQL cluster on loopback only"]
async fn guestbook_postgres() -> Result<()> {
    let port = std::env::var("ROSETTA_V64_TEST_PORT")?.parse::<u16>()?;
    let base = format!("postgres://v64@127.0.0.1:{port}");
    let mut admin = sqlx::PgConnection::connect(&format!("{base}/postgres")).await?;
    let name = format!("v64_{}", rand::random::<u64>());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut admin)
        .await?;
    let url = format!("{base}/{name}");
    let result: Result<()> = async {
        upgrade!(&url, sqlx::PgConnection, "postgres");
        Ok(())
    }
    .await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut admin)
        .await?;
    result
}
