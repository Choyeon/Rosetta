use anyhow::Result;
use rosetta_database::{Database, Kind, Term};

pub async fn scores(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Blog", "owner", "fixture").await?;
    db.create_term(
        Kind::Tag,
        &Term {
            slug: "tag".into(),
            name: "Tag".into(),
            ..Term::default()
        },
    )
    .await?;
    for (slug, title, len) in [
        ("best", 60, 300),
        ("medium", 10, 100),
        ("low", 9, 99),
        ("lower", 61, 99),
        ("empty", 9, 0),
        ("future", 10, 300),
        ("removed", 10, 300),
    ] {
        let tags = ["tag".to_owned()];
        db.publish_with_terms(
            slug,
            &"界".repeat(title),
            &"🦀".repeat(len.max(1)),
            None,
            (slug == "best").then_some(&tags[..]),
        )
        .await?;
    }
    db.withdraw("removed", "base", None).await?;
    let update = "UPDATE posts SET published_at='2020-01-01 00:00:00';
                UPDATE posts SET published_at='2099-01-01 00:00:00' WHERE slug='future';
                UPDATE posts SET excerpt='' WHERE slug='empty'";
    if url.starts_with("sqlite:") {
        sqlx::raw_sql(update)
            .execute(&sqlx::SqlitePool::connect(url).await?)
            .await?;
    } else {
        sqlx::raw_sql(update)
            .execute(&sqlx::PgPool::connect(url).await?)
            .await?;
    }
    let first = db.seo_scores(1, 2).await?;
    assert_eq!((first.total, first.total_pages), (5, 3));
    assert_eq!(first.items[0].slug, "empty");
    assert_eq!(first.items[0].score, 10);
    assert_eq!(
        first.items[0].suggestions,
        [
            "标题长度建议控制在 10–60 字符",
            "补充文章摘要（excerpt）",
            "添加封面图以提升点击率",
            "正文过短，建议不少于 300 字",
            "为文章添加至少一个标签"
        ]
    );
    assert_eq!(first.items[1].slug, "lower");
    let rows = db.seo_scores(1, 100).await?.items;
    assert_eq!(
        rows.iter()
            .map(|r| (r.slug.as_str(), r.score))
            .collect::<Vec<_>>(),
        [
            ("empty", 10),
            ("lower", 30),
            ("low", 30),
            ("medium", 55),
            ("best", 80)
        ]
    );
    assert_eq!(rows[3].suggestions[1], "正文偏短，建议不少于 300 字");
    assert_eq!(rows[4].suggestions, ["添加封面图以提升点击率"]);
    let live = db.seo_article(rows[4].id).await?.unwrap();
    assert_eq!(live.slug, "best");
    assert_eq!(live.username.as_deref(), Some("owner"));
    assert_eq!(live.published, "2020-01-01 00:00:00");
    let urls = db.seo_sitemap_posts().await?;
    assert_eq!(urls.len(), 5);
    assert!(urls.contains(&(live.slug, live.modified)));
    for id in [6, 7, 999] {
        assert!(db.seo_article(id).await?.is_none());
    }
    let beyond = db.seo_scores(i64::MAX, 100).await?;
    assert!(beyond.items.is_empty());
    assert_eq!(beyond.total, 5);
    assert!(db.seo_scores(0, 10).await.is_err());
    assert!(db.seo_scores(1, 101).await.is_err());
    Ok(())
}
