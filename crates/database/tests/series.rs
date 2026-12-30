use anyhow::Result;
use rosetta_database::{Database, SeriesInput};

fn series(slug: &str) -> SeriesInput {
    SeriesInput {
        title: format!("系列 {slug}"),
        title_en: format!("Series {slug}"),
        title_ja: format!("シリーズ {slug}"),
        title_zh_hant: format!("系列 {slug}"),
        description: Some("说明".into()),
        description_en: Some("Description".into()),
        description_ja: None,
        description_zh_hant: None,
        slug: slug.into(),
        cover_image: None,
        is_active: true,
        sort_order: 0,
    }
}

#[tokio::test]
async fn series_counts_and_chapters_use_public_visibility() -> Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Blog", "owner", "test-hash").await?;
    let created = db.create_series(&series("rust-series")).await?.unwrap();
    assert_eq!(created.slug, "rust-series");
    assert!(db.create_series(&series("rust-series")).await?.is_none());

    db.publish("visible", "Visible chapter", "text").await?;
    db.set_post_series("visible", Some(created.id), 2).await?;
    db.publish("hidden", "Hidden chapter", "text").await?;
    db.set_post_series("hidden", Some(created.id), 1).await?;
    assert!(db.withdraw("hidden", "base", None).await?);

    let public = db.series_list(true).await?;
    assert_eq!(public[0].post_count, 1);
    let chapters = db.series_chapters(created.id, true).await?;
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].slug, "visible");
    assert_eq!(chapters[0].series_order, 2);
    assert_eq!(db.series_post_count(created.id).await?, 2);
    assert_eq!(db.series_suggestions("rust").await?[0].slug, "visible");

    let mut inactive = series("inactive");
    inactive.is_active = false;
    let inactive = db.create_series(&inactive).await?.unwrap();
    assert!(db.series("inactive", true).await?.is_none());
    assert!(db.series("inactive", false).await?.is_some());
    assert!(db.toggle_series(inactive.id).await?.unwrap().is_active);
    assert!(db.delete_series(inactive.id).await?);
    Ok(())
}

#[tokio::test]
async fn series_hidden_future_trash_and_rollback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("series.db").display()
    );
    let db = Database::connect(&url).await?;
    db.install("Blog", "owner", "test-hash").await?;
    let id = db.create_series(&series("manual")).await?.unwrap().id;
    for slug in ["today", "future"] {
        db.publish(slug, "Guide", "Body").await?;
        db.set_post_series(slug, Some(id), 4).await?;
    }
    let conn = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE posts SET published_at='2099-01-01 00:00:00' WHERE slug='future'")
        .execute(&conn)
        .await?;
    assert_eq!(db.series_list(true).await?[0].post_count, 1);
    assert_eq!(db.series_list(false).await?[0].post_count, 2);
    assert_eq!(db.series_chapters(id, true).await?[0].slug, "today");
    for term in ["guide", "manual"] {
        let rows = db.series_suggestions(term).await?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].slug, "today");
    }
    assert_eq!(db.sitemap_post_slugs(1).await?, ["today"]);
    let links = db.seo_sitemap_posts().await?;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].0, "today");
    assert_eq!(db.sitemap_check().await?.url_count, 1);
    let stats = db.site_stats().await?;
    assert_eq!((stats.total_posts, stats.total_words), (1, 4));
    let brief = db.article_head("today").await?.unwrap().series.unwrap();
    assert_eq!((brief.position, brief.post_count), (1, 1));
    assert!(brief.prev.is_none() && brief.next.is_none());
    assert!(db.article_head("future").await?.is_none());
    assert_eq!(db.sitemap_posts().await?.len(), 1);
    let bad = rosetta_database::PostSelection {
        series: Some(rosetta_database::SeriesPlacement {
            id: Some(888),
            order: 1,
        }),
        ..Default::default()
    };
    assert!(
        db.save_article(None, "today", "Invalid", "Text", bad)
            .await
            .is_err()
    );
    assert_eq!(db.post("today").await?.unwrap().title, "Guide");
    let trash = db.trash_post("today", None).await?.unwrap();
    assert!(db.series_list(true).await?.is_empty());
    assert!(db.sitemap_authors().await?.is_empty());
    db.restore_trash(trash).await?;
    assert_eq!(db.post("today").await?.unwrap().series_id, Some(id));
    assert!(db.withdraw("today", "base", None).await?);
    let draft = db.draft("today").await?.unwrap();
    assert_eq!((draft.series_id, draft.series_order), (Some(id), 4));
    let trash = db.trash_post("today", Some(draft.version)).await?.unwrap();
    db.restore_trash(trash).await?;
    assert_eq!(db.draft("today").await?.unwrap().series_id, Some(id));
    db.delete_series(id).await?;
    let draft = db.draft("today").await?.unwrap();
    assert_eq!((draft.series_id, draft.series_order), (None, 0));
    assert!(db.editor_post("today").await?.unwrap().series_id.is_none());
    conn.close().await;
    Ok(())
}
