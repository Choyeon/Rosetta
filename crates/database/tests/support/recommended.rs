use anyhow::Result;
use rosetta_database::{
    Database, DraftInput, Kind, ReadingTarget,
    RecommendationAudience::{Anonymous, Reader},
    RecommendationList,
    RecommendationRequest::{Home, Page},
    Role, Term,
    batch::{Change, Filter},
};

fn ids(list: &RecommendationList) -> Vec<i64> {
    list.items.iter().map(|row| row.id).collect()
}

fn all() -> rosetta_database::RecommendationRequest {
    Page {
        page: 1,
        page_size: 100,
    }
}

async fn tagged(db: &Database, slug: &str, labels: &[&str]) -> Result<()> {
    let tags = labels.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let input = DraftInput {
        slug,
        title: slug,
        body: "published",
        category: Some("rare"),
        tags: &tags,
        base_version: None,
    };
    let v = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(
        db.publish_draft_at(input, v, Some("2024-03-15T10:30:00.000000000Z"))
            .await?
    );
    Ok(())
}

async fn setup(url: &str) -> Result<Database> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    for (kind, slug) in [
        (Kind::Tag, "common"),
        (Kind::Tag, "rare"),
        (Kind::Category, "rare"),
    ] {
        db.create_term(
            kind,
            &Term {
                slug: slug.into(),
                name: slug.into(),
                ..Term::default()
            },
        )
        .await?;
    }
    Ok(db)
}

pub async fn weights(url: &str) -> Result<()> {
    let db = setup(url).await?;
    let owner = db.user(1).await?.unwrap();
    let other = db
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    tagged(&db, "control", &[]).await?;
    tagged(&db, "one", &["rare"]).await?;
    tagged(&db, "two", &["common"]).await?;
    tagged(&db, "all", &["common", "rare"]).await?;
    tagged(&db, "read-one", &["common"]).await?;
    tagged(&db, "read-both", &["common", "rare"]).await?;
    // Seven views give ~0.102 points, between one and two thirds of 0.20.
    let generation = db.article_head("control").await?.unwrap().generation;
    for _ in 0..7 {
        assert!(db.record_view("control", generation).await?);
    }
    let anon = ids(&db.recommended_posts(all(), Anonymous(Some(12))).await?);
    assert_eq!(
        ids(&db.recommended_posts(all(), Reader(&owner)).await?),
        [1, 2, 3, 4, 5, 6]
    );
    for id in [1, 5, 6, 6, 6, 6, 6] {
        assert!(db.record_reading(&owner, ReadingTarget::Id(id)).await?);
    }
    assert!(db.record_reading(&other, ReadingTarget::Id(2)).await?);
    assert_eq!(
        ids(&db.recommended_posts(all(), Reader(&other)).await?),
        [2, 4, 6, 1, 3, 5]
    );
    let mut paged = Vec::new();
    for page in 1..=3 {
        let list = db
            .recommended_posts(Page { page, page_size: 2 }, Reader(&owner))
            .await?;
        assert_eq!(list.total, 6);
        paged.extend(ids(&list));
    }
    assert_eq!(paged, [4, 6, 3, 5, 1, 2]);
    assert_eq!(
        ids(&db.recommended_posts(all(), Anonymous(Some(12))).await?),
        anon
    );
    assert_eq!(db.author_post_totals(1).await?, (6, 7));
    // A stale account version must not authorize a preference read.
    let banned = db
        .change_access(&rosetta_database::User {
            is_banned: true,
            ..other.clone()
        })
        .await?
        .unwrap();
    assert_eq!(
        ids(&db.recommended_posts(all(), Reader(&other)).await?),
        [1, 2, 3, 4, 5, 6]
    );
    let active = db
        .change_access(&rosetta_database::User {
            is_banned: false,
            ..banned
        })
        .await?
        .unwrap();
    assert_eq!(
        ids(&db.recommended_posts(all(), Reader(&other)).await?),
        [1, 2, 3, 4, 5, 6]
    );
    assert_eq!(
        ids(&db.recommended_posts(all(), Reader(&active)).await?),
        [2, 4, 6, 1, 3, 5]
    );
    Ok(())
}

pub async fn reader_lifecycle(url: &str) -> Result<()> {
    let db = setup(url).await?;
    let reader = db.user(1).await?.unwrap();
    let audience = Reader(&reader);
    let second = Database::connect(url).await?;
    tagged(&db, "control", &[]).await?;
    tagged(&db, "red", &["rare"]).await?;
    tagged(&db, "blue", &["common"]).await?;
    tagged(&db, "source", &["common"]).await?;
    assert!(db.record_reading(&reader, ReadingTarget::Id(4)).await?);
    let draft = DraftInput {
        slug: "source",
        title: "Private",
        body: "Private",
        category: None,
        tags: &["rare".into()],
        base_version: Some("base"),
    };
    let version = db.save_draft(draft.clone(), None).await?.unwrap();
    assert_eq!(
        ids(&second.recommended_posts(all(), audience).await?),
        [3, 4, 1, 2]
    );
    assert!(db.withdraw("source", "base", Some(version)).await?);
    assert_eq!(
        ids(&second.recommended_posts(all(), audience).await?),
        [1, 2, 3]
    );
    let version = db.draft("source").await?.unwrap().version;
    assert!(db.publish_draft(draft, version).await?);
    assert_eq!(
        ids(&second.recommended_posts(all(), audience).await?),
        [2, 4, 1, 3]
    );
    let trash = db.trash_post("source", None).await?.unwrap();
    tagged(&db, "source", &["common"]).await?;
    assert_eq!(
        second.recommended_posts(all(), audience).await?.items[0]
            .post
            .slug,
        "control"
    );
    let replacement = db.trash_post("source", None).await?.unwrap();
    assert!(db.purge_trash(replacement).await?);
    assert!(db.restore_trash(trash).await?.is_some());
    let reopened = Database::connect(url).await?;
    assert_eq!(
        reopened.recommended_posts(all(), audience).await?.items[0]
            .post
            .slug,
        "red"
    );
    let trash = db.trash_post("source", None).await?.unwrap();
    second.clear_reading_history(&reader).await?;
    assert!(db.restore_trash(trash).await?.is_some());
    assert_eq!(
        reopened.recommended_posts(all(), audience).await?.items[0]
            .post
            .slug,
        "control"
    );
    Ok(())
}

async fn timed(db: &Database, slug: &str, at: &str) -> Result<()> {
    let input = DraftInput {
        slug,
        title: slug,
        body: "published copy",
        category: None,
        tags: &[],
        base_version: None,
    };
    let version = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(db.publish_draft_at(input, version, Some(at)).await?);
    Ok(())
}

pub async fn pagination(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    for (page, page_size) in [(0, 12), (-1, 1), (1, 0), (1, 101)] {
        assert!(
            db.recommended_posts(Page { page, page_size }, Anonymous(None))
                .await
                .is_err()
        );
    }
    for n in 1..=27 {
        timed(&db, &format!("item-{n}"), "2024-03-15T10:30:00.000000000Z").await?;
        if n == 21 {
            let home = db.recommended_posts(Home, Anonymous(None)).await?;
            assert_eq!(home.latest.len(), 20);
            assert!(home.items.is_empty(), "hide the single non-duplicate");
        }
    }
    // Equal timestamps: latest uses descending id, score ties use ascending id.
    let all = Page {
        page: 1,
        page_size: 100,
    };
    let results = db.recommended_posts(all, Anonymous(None)).await?;
    assert_eq!(ids(&results), (1..=27).collect::<Vec<_>>());
    assert_eq!(
        ids(&db.recommended_posts(Home, Anonymous(None)).await?),
        [1, 2, 3, 4]
    );
    let endless = Page {
        page: i64::MAX,
        page_size: 100,
    };
    let empty = db.recommended_posts(endless, Anonymous(None)).await?;
    assert!(empty.items.is_empty() && empty.total == 27);
    for seed in [None, Some(123)] {
        let list = db
            .recommended_posts(
                Page {
                    page: 1,
                    page_size: 100,
                },
                Anonymous(seed),
            )
            .await?;
        let mut actual = Vec::new();
        for page in 1..=5 {
            let list = db
                .recommended_posts(Page { page, page_size: 7 }, Anonymous(seed))
                .await?;
            assert_eq!(list.total, 27);
            actual.extend(ids(&list));
        }
        assert_eq!(actual, ids(&list));
        assert_eq!(actual != ids(&results), seed.is_some());
        let home = db.recommended_posts(Home, Anonymous(seed)).await?;
        let mut expected: Vec<_> = actual
            .into_iter()
            .take(8)
            .filter(|&id| id <= 7)
            .take(4)
            .collect();
        if expected.len() < 2 {
            expected.clear();
        }
        assert_eq!(ids(&home), expected);
    }
    let rows = db.management_posts(Filter::Live, 50, 0).await?;
    let first = rows.iter().find(|p| p.slug == "item-1").unwrap();
    assert!(db.apply_batch(&[(first, Change::Pin(true))]).await?);
    let home = db.recommended_posts(Home, Anonymous(None)).await?;
    assert_eq!(home.latest[0].slug, "item-1");
    assert_eq!(ids(&home), [2, 3, 4, 5]);
    // Only one of the top eight remains outside the main list. Never
    // promote positions nine and below to fill a missing section.
    for i in 9..=14 {
        let slug = format!("item-{i}");
        let generation = db.article_head(&slug).await?.unwrap().generation;
        assert!(db.record_view(&slug, generation).await?);
    }
    assert!(
        db.recommended_posts(Home, Anonymous(None))
            .await?
            .items
            .is_empty()
    );
    Ok(())
}

pub async fn visibility(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    let page = || Page {
        page: 1,
        page_size: 12,
    };
    timed(&db, "recommended", "2000-01-01T12:00:00.000000000Z").await?;
    timed(&db, "future", "2096-02-29T00:00:00.000000000Z").await?;
    timed(&db, "fresh", "2025-08-01T00:00:00.000000000Z").await?;
    let private = DraftInput {
        slug: "private",
        title: "private",
        body: "hidden",
        category: None,
        tags: &[],
        base_version: None,
    };
    db.save_draft(private, None).await?;
    let first = reader.recommended_posts(page(), Anonymous(None)).await?;
    assert_eq!(ids(&first), [3, 1]);
    assert_eq!(first.total, 2);
    let generation = db.article_head("recommended").await?.unwrap().generation;
    assert!(db.record_view("recommended", generation).await?);
    let reread = reader.recommended_posts(page(), Anonymous(None)).await?;
    assert_eq!(ids(&reread), [1, 3]);
    assert_eq!(reread.items[0].views, 1);
    assert!(db.withdraw("fresh", "base", None).await?);
    let live = reader.recommended_posts(Home, Anonymous(Some(10))).await?;
    assert_eq!(live.total, 1);
    assert_eq!(live.latest.len(), 1);
    assert_eq!(live.latest[0].slug, "recommended");
    let trash = db.trash_post("recommended", None).await?.unwrap();
    assert_eq!(
        reader
            .recommended_posts(page(), Anonymous(None))
            .await?
            .total,
        0
    );
    db.publish("recommended", "New occupant", "text").await?;
    let current = reader.recommended_posts(page(), Anonymous(None)).await?;
    assert_eq!(current.items[0].post.title, "New occupant");
    assert_eq!(current.items[0].views, 0);
    db.trash_post("recommended", None).await?;
    db.restore_trash(trash).await?;
    drop(db);
    drop(reader);
    let reopened = Database::connect(url).await?;
    let original = reopened.recommended_posts(page(), Anonymous(None)).await?;
    assert_eq!(original.items.len(), 1);
    assert_eq!(original.items[0].post.title, "recommended");
    assert_eq!(original.items[0].views, 1);
    Ok(())
}
