use anyhow::Result;
use rosetta_database::{Candidate, Database, DraftInput, Kind, LikeAction, ReadingTarget, Term};

const STAMP: &str = "2024-03-01T00:00:00.000000000Z";

async fn timed(db: &Database, slug: &str, at: &str) -> Result<()> {
    let d = DraftInput {
        slug,
        title: slug,
        body: "same",
        category: None,
        tags: &[],
        base_version: None,
    };
    let v = db.save_draft(d.clone(), None).await?.unwrap();
    assert!(db.publish_draft_at(d, v, Some(at)).await?);
    Ok(())
}

async fn corpus(db: &Database, slug: &str, limit: u8) -> Result<Vec<Candidate>> {
    Ok(db
        .similar_pool(slug, false, limit)
        .await?
        .into_iter()
        .map(|row| row.candidate)
        .collect())
}

pub async fn engagement(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let other = Database::connect(url).await?;
    let owner = db.user(1).await?.unwrap();
    for slug in ["anchor", "liked", "viewed"] {
        timed(&db, slug, STAMP).await?;
    }
    let before = corpus(&other, "anchor", 6).await?;
    let target = ReadingTarget::Slug("liked", None);
    let generation = db.article_head("viewed").await?.unwrap().generation;
    assert!(db.record_view("viewed", generation).await?);
    assert!(
        db.change_like(&owner, target, LikeAction::Toggle)
            .await?
            .unwrap()
            .liked
    );
    let pool = other.similar_pool("1", true, 6).await?;
    assert_eq!(
        pool.iter()
            .map(|r| (r.candidate.slug.as_str(), r.views, r.likes_count))
            .collect::<Vec<_>>(),
        [("anchor", 0, 0), ("viewed", 1, 0), ("liked", 0, 1)]
    );
    assert!(pool[1].heat() > pool[2].heat() && pool[2].heat() > 0.0);
    assert_eq!(corpus(&other, "anchor", 6).await?, before);
    assert!(db.withdraw("liked", "base", None).await?);
    assert_eq!(other.similar_pool("anchor", false, 6).await?.len(), 2);
    db.trash_post("liked", db.draft_version("liked").await?)
        .await?
        .unwrap();
    timed(&db, "liked", STAMP).await?;
    let reopened = Database::connect(url).await?;
    let fresh = reopened.similar_pool("anchor", false, 6).await?;
    assert_eq!(fresh[1].candidate.slug, "liked");
    assert_eq!(fresh[1].heat(), 0.0);
    assert_eq!(fresh[2].candidate, pool[1].candidate);
    assert_eq!(fresh[2].views, 1);
    assert!(reopened.similar_bodies(&before).await?.is_none());
    Ok(())
}

pub async fn visibility(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    for (kind, slug) in [
        (Kind::Category, "rust"),
        (Kind::Tag, "rust"),
        (Kind::Tag, "news"),
        (Kind::Tag, "web"),
    ] {
        assert!(
            db.create_term(
                kind,
                &Term {
                    slug: slug.into(),
                    name: slug.into(),
                    ..Default::default()
                }
            )
            .await?
        );
    }
    let tags = ["rust".into(), "news".into()];
    assert!(
        db.publish_with_terms("anchor", "Anchor", "Base", Some("rust"), Some(&tags))
            .await?
    );
    let alone = reader.similar_pool("anchor", false, 6).await?;
    assert_eq!(alone.len(), 1);
    assert!(
        alone[0]
            .candidate
            .matches(&reader.article_page_head("anchor").await?.unwrap())
    );
    assert!(reader.similar_pool("1", false, 6).await?.is_empty());
    assert_eq!(reader.similar_pool("1", true, 6).await?, alone);
    timed(&db, "future", "2096-02-29T23:59:59.000000000Z").await?;
    assert!(reader.similar_pool("future", false, 6).await?.is_empty());
    assert!(reader.similar_pool("2", true, 6).await?.is_empty());
    let d = DraftInput {
        slug: "1",
        title: "Private",
        body: "unpublished",
        category: Some("rust"),
        tags: &tags,
        base_version: None,
    };
    let v = db.save_draft(d.clone(), None).await?.unwrap();
    db.schedule_draft("1", v, Some("2099-01-01T00:00:00.000000000Z"))
        .await?
        .unwrap();
    assert!(reader.similar_pool("1", true, 6).await?.is_empty());
    assert_eq!(reader.similar_pool("anchor", false, 6).await?, alone);

    let long = "文".repeat(5000);
    assert!(
        db.publish_with_terms("both", "Both", &long, Some("rust"), Some(&tags))
            .await?
    );
    assert!(
        db.publish_with_terms(
            "one",
            "One",
            "Body",
            None,
            Some(&["rust".into(), "web".into()])
        )
        .await?
    );
    timed(&db, "recent", STAMP).await?;
    let rows = corpus(&reader, "anchor", 6).await?;
    assert_eq!(rows.len(), 4);
    let both = rows.iter().position(|r| r.slug == "both").unwrap();
    let one = rows.iter().find(|r| r.slug == "one").unwrap();
    assert_eq!(
        (rows[both].shared_tags, rows[both].same_category),
        (2, true)
    );
    assert_eq!(
        (one.tag_count, one.shared_tags, one.same_category),
        (2, 1, false)
    );
    assert_eq!(
        reader.similar_bodies(&rows).await?.unwrap()[both],
        "文".repeat(4096)
    );
    assert!(
        db.update("both", "Both", &format!("{long} revised"))
            .await?
    );
    assert!(reader.similar_bodies(&rows).await?.is_none());
    let fresh = corpus(&reader, "anchor", 6).await?;
    assert_ne!(rows, fresh);
    assert!(db.withdraw("both", "base", None).await?);
    assert!(reader.similar_bodies(&fresh).await?.is_none());
    assert!(reader.similar_pool("both", false, 6).await?.is_empty());
    assert!(
        reader
            .similar_pool("anchor", false, 6)
            .await?
            .iter()
            .all(|r| r.candidate.slug != "both")
    );
    db.trash_post("both", db.draft_version("both").await?)
        .await?
        .unwrap();
    assert!(db.publish("both", "Replacement", "New").await?);
    assert!(reader.similar_bodies(&fresh).await?.is_none());
    assert!(db.delete_term(Kind::Tag, "rust").await?);
    let reopened = Database::connect(url).await?;
    let changed = corpus(&reopened, "anchor", 6).await?;
    assert_eq!(changed.len(), 4);
    assert_eq!(changed[0].tag_count, 1);
    assert!(
        changed
            .iter()
            .all(|r| !r.same_category && r.shared_tags == 0)
    );
    assert!(changed.iter().any(|r| r.title == "Replacement"));
    assert!(db.withdraw("anchor", "base", None).await?);
    assert!(reader.similar_pool("anchor", false, 6).await?.is_empty());
    assert!(reader.similar_bodies(&changed).await?.is_none());
    Ok(())
}

pub async fn bounds(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let tag = Term {
        slug: "old".into(),
        name: "Old".into(),
        ..Default::default()
    };
    assert!(db.create_term(Kind::Tag, &tag).await?);
    let tags = [tag.slug];
    timed(&db, "origin", STAMP).await?;
    timed(&db, "older", "2024-02-29T23:59:59.000000000Z").await?;
    for i in 0..10 {
        timed(&db, &format!("p{i}"), STAMP).await?;
    }
    assert!(db.similar_pool("origin", false, 0).await.is_err());
    assert!(db.similar_pool("origin", false, 21).await.is_err());
    let recent = corpus(&db, "origin", 1).await?;
    assert_eq!(
        recent.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(),
        ["origin", "p9", "p8", "p7", "p6", "p5", "p4"]
    );
    for slug in ["origin", "older", "p9"] {
        assert!(
            db.update_with_terms(slug, slug, "same", None, Some(&tags))
                .await?
        );
    }
    let supplemented = corpus(&db, "origin", 1).await?;
    assert_eq!(
        supplemented
            .iter()
            .map(|r| r.slug.as_str())
            .collect::<Vec<_>>(),
        ["origin", "p9", "p8", "p7", "p6", "older"]
    );
    for i in 0..301 {
        assert!(
            db.publish_with_terms(&format!("m{i}"), "Match", "same", None, Some(&tags))
                .await?
        );
    }
    let full = corpus(&db, "origin", 20).await?;
    assert_eq!(full.len(), 301);
    assert_eq!(full[1].slug, "m300");
    assert_eq!(full.last().unwrap().slug, "m1");
    assert_eq!(db.similar_bodies(&full).await?.unwrap().len(), 301);
    Ok(())
}
