use anyhow::Result;
use rosetta_database::{
    Database, Kind, Term, UnknownTerm,
    import_export::{Conflict, Filter, Incoming, Package},
};
fn post(slug: &str, draft: bool) -> Incoming {
    Incoming {
        slug: slug.into(),
        title: "Sample".into(),
        body: "Test text".into(),
        draft,
        category: Some("news".into()),
        tags: vec!["rust".into()],
        pinned: true,
        created: Some("2026-01-02T23:59:59.999999999Z".into()),
        published: Some("2026-01-01T10:00:00.000000000Z".into()),
        views: 4,
    }
}
async fn contract(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Test", "owner", "synthetic").await?;
    let mut package = Package {
        terms: vec![
            (
                Kind::Category,
                Term {
                    slug: "news".into(),
                    name: "新闻".into(),
                    ..Default::default()
                },
            ),
            (
                Kind::Tag,
                Term {
                    slug: "rust".into(),
                    name: "Rust".into(),
                    ..Default::default()
                },
            ),
        ],
        posts: vec![post("sample", false), post("pending", true)],
    };
    package.posts[1].tags.push("missing".into());
    let err = db
        .import_package(1, false, &package, false, false)
        .await
        .unwrap_err();
    assert!(err.is::<UnknownTerm>(), "{err}");
    assert!(db.terms(Kind::Category).await?.is_empty());
    assert!(db.post("sample").await?.is_none());
    assert!(db.draft("pending").await?.is_none());
    package.posts[1].tags.pop();
    let result = db.import_package(1, false, &package, false, true).await?;
    assert_eq!((result.written, result.terms), (2, 2));
    let snapshot = db
        .transfer_snapshot(
            Filter {
                drafts: true,
                ..Default::default()
            },
            true,
            true,
            false,
        )
        .await?;
    assert_eq!(snapshot.counts.len(), 13);
    assert_eq!(snapshot.counts["posts"], 2);
    assert_eq!(snapshot.inventory["users"], vec![1]);
    assert_eq!(snapshot.posts[0].terms.len(), 2);
    assert_eq!(snapshot.posts[1].terms.len(), 2);
    assert_eq!(snapshot.posts[1].views, 4);
    assert_eq!(
        snapshot.posts[1].published_at.as_deref(),
        Some("2026-01-01T10:00:00Z")
    );
    assert!(snapshot.posts.iter().all(|p| p.is_pinned));
    let before = db.draft_version("pending").await?;
    let stable = snapshot.posts[1].id;
    package.posts[0].title = "Updated".into();
    package.posts[1].title = "New draft".into();
    assert_eq!(
        db.import_package(1, false, &package, false, false)
            .await?
            .skipped,
        2
    );
    let err = db
        .import_package(2, true, &package, true, false)
        .await
        .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<Conflict>(),
        Some(Conflict::Foreign)
    ));
    package.posts[1].draft = false;
    let err = db
        .import_package(1, false, &package, true, false)
        .await
        .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<Conflict>(),
        Some(Conflict::Lifecycle)
    ));
    assert_eq!(db.post("sample").await?.unwrap().title, "Sample");
    package.posts[1].draft = true;
    assert_eq!(
        db.import_package(1, false, &package, true, true)
            .await?
            .written,
        2
    );
    assert!(db.draft_version("pending").await? > before);
    assert_eq!(db.draft("pending").await?.unwrap().title, "New draft");
    let filtered = db
        .transfer_snapshot(
            Filter {
                author: Some(1),
                from: Some("2026-01-02".into()),
                ..Default::default()
            },
            false,
            false,
            false,
        )
        .await?;
    assert_eq!(filtered.posts.len(), 1);
    assert_eq!(filtered.posts[0].id, stable);
    assert_eq!(filtered.posts[0].title, "Updated");
    assert_eq!(filtered.posts[0].body, "");
    assert_eq!(
        db.transfer_snapshot(
            Filter {
                author: Some(2),
                drafts: true,
                ..Default::default()
            },
            false,
            true,
            true
        )
        .await?
        .counts["posts"],
        0
    );
    Ok(())
}
#[tokio::test]
async fn sqlite_import_export() -> Result<()> {
    contract("sqlite::memory:").await
}

#[tokio::test]
#[ignore = "requires disposable v60 PostgreSQL on loopback"]
async fn postgres_import_export() -> Result<()> {
    use sqlx::postgres::PgConnectOptions;
    let url = std::env::var("ROSETTA_V60_TEST_PG")?;
    let opts = url.parse::<PgConnectOptions>()?;
    anyhow::ensure!(
        opts.get_host() == "127.0.0.1"
            && opts.get_socket().is_none()
            && opts.get_username() == "v60"
            && opts.get_database() == Some("postgres")
    );
    let root = url
        .strip_suffix("/postgres")
        .ok_or_else(|| anyhow::anyhow!("expected a disposable cluster"))?;
    let pool = sqlx::PgPool::connect_with(opts).await?;
    let name = format!("transfer_{:x}", rand::random::<u64>());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&pool)
        .await?;
    let target = format!("{root}/{name}");
    let local = tokio::task::LocalSet::new();
    let result = local
        .run_until(local.spawn_local(async move { contract(&target).await }))
        .await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&pool)
        .await?;
    result?
}
