//! Storage contracts for the two independent taxonomy namespaces.

use anyhow::Result;
use rosetta_database::{
    Database,
    Kind::{Category, Tag},
    Term, UnknownTerm,
};

fn term(slug: &str) -> Term {
    Term {
        slug: slug.into(),
        name: format!("中文 {slug}"),
        name_en: "English".into(),
        name_ja: "日本語".into(),
        name_zh_hant: "繁體".into(),
    }
}

async fn installed() -> Result<Database> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Blog", "owner", "test-hash").await?;
    for (kind, slug) in [(Category, "a"), (Category, "b"), (Tag, "a"), (Tag, "z")] {
        db.create_term(kind, &term(slug)).await?;
    }
    Ok(db)
}

#[tokio::test]
async fn names_and_counts_follow_only_their_own_namespace() -> Result<()> {
    let db = installed().await?;
    assert!(!db.create_term(Category, &term("a")).await?);
    assert_eq!(db.terms(Tag).await?.len(), 2);
    assert_eq!(db.term(Category, "a").await?.unwrap().count, 0);
    assert!(db.term(Tag, "b").await?.is_none());
    assert!(!db.update_term(Tag, &term("b")).await?);
    db.publish_with_terms("one", "One", "Text", Some("a"), Some(&["z".into()]))
        .await?;
    assert_eq!(db.term(Category, "a").await?.unwrap().count, 1);
    assert_eq!(db.term(Tag, "a").await?.unwrap().count, 0);
    let mut renamed = term("a");
    renamed.name_en = "New title".into();
    assert!(db.update_term(Category, &renamed).await?);
    assert_eq!(db.post("one").await?.unwrap().category, Some(renamed));
    assert_eq!(db.term(Tag, "a").await?.unwrap().term, term("a"));
    Ok(())
}

#[tokio::test]
async fn unknown_selections_roll_back_the_article_and_all_assignments() -> Result<()> {
    let db = installed().await?;
    // The slug exists, but only as a tag.
    let error = db
        .publish_with_terms("one", "One", "Original", Some("z"), None)
        .await
        .unwrap_err();
    assert!(error.is::<UnknownTerm>());
    assert_eq!(db.post_count().await?, 0);
    assert!(
        db.publish_with_terms("one", "One", "Original", Some("a"), Some(&["z".into()]))
            .await?
    );
    let error = db
        .update_with_terms(
            "one",
            "New title",
            "New body",
            Some("b"),
            Some(&["a".into(), "missing".into()]),
        )
        .await
        .unwrap_err();
    assert!(error.is::<UnknownTerm>());
    assert!(
        !db.publish_with_terms("one", "Duplicate", "Other", Some("b"), Some(&[]))
            .await?
    );
    assert!(
        !db.update_with_terms("missing", "Missing", "Other", Some("b"), Some(&[]))
            .await?
    );
    let post = db.post("one").await?.unwrap();
    assert_eq!(post.title, "One");
    assert_eq!(post.body, "Original");
    assert_eq!(post.category, Some(term("a")));
    assert_eq!(post.tags, [term("z")]);
    assert_eq!(db.term(Tag, "a").await?.unwrap().count, 0);
    Ok(())
}

#[tokio::test]
async fn partial_updates_distinguish_omission_from_explicit_removal() -> Result<()> {
    let db = installed().await?;
    let tags = ["z".into(), "a".into(), "z".into()];
    db.publish_with_terms("one", "One", "Text", Some("a"), Some(&tags))
        .await?;
    db.update("one", "Revised", "More").await?;
    let post = db.post("one").await?.unwrap();
    assert_eq!(post.category, Some(term("a")));
    assert_eq!(post.tags, [term("a"), term("z")]);
    db.update_with_terms("one", "One", "Text", Some(""), None)
        .await?;
    let post = db.post("one").await?.unwrap();
    assert!(post.category.is_none());
    assert_eq!(post.tags, [term("a"), term("z")]);
    db.update_with_terms("one", "One", "Text", Some("b"), None)
        .await?;
    db.update_with_terms("one", "One", "Text", None, Some(&[]))
        .await?;
    let post = db.post("one").await?.unwrap();
    assert_eq!(post.category, Some(term("b")));
    assert!(post.tags.is_empty());
    Ok(())
}

#[tokio::test]
async fn deleting_either_end_only_detaches_the_relevant_assignments() -> Result<()> {
    let db = installed().await?;
    db.publish_with_terms(
        "one",
        "One",
        "Text",
        Some("a"),
        Some(&["a".into(), "z".into()]),
    )
    .await?;
    assert!(db.delete_term(Tag, "a").await?);
    assert!(!db.delete_term(Tag, "a").await?);
    assert!(db.create_term(Tag, &term("a")).await?);
    let post = db.post("one").await?.unwrap();
    assert_eq!(post.category, Some(term("a")));
    assert_eq!(post.tags, [term("z")]);
    assert!(db.delete("one").await?);
    assert_eq!(db.term(Tag, "z").await?.unwrap().count, 0);
    assert_eq!(db.term(Category, "a").await?.unwrap().count, 0);
    Ok(())
}

#[tokio::test]
async fn pagination_applies_both_filters_before_loading_all_selected_tags() -> Result<()> {
    let db = installed().await?;
    for i in 0..15 {
        let category = if i % 2 == 0 { "a" } else { "b" };
        let mut tags = vec!["z".into()];
        if i % 3 == 0 {
            tags.push("a".into());
        }
        db.publish_with_terms(
            &format!("post-{i}"),
            "One",
            "Text",
            Some(category),
            Some(&tags),
        )
        .await?;
    }
    assert_eq!(db.filtered_posts(None, Some("a"), 20, 0).await?.len(), 5);
    assert_eq!(db.filtered_posts(Some("a"), None, 20, 0).await?.len(), 8);
    let page = db.filtered_posts(Some("a"), Some("a"), 2, 0).await?;
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].slug, "post-12");
    assert_eq!(page[1].slug, "post-6");
    for post in page {
        assert_eq!(post.category, Some(term("a")));
        assert_eq!(post.tags, [term("a"), term("z")]);
    }
    let page = db.filtered_posts(Some("a"), Some("a"), 2, 2).await?;
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].slug, "post-0");
    assert!(
        db.filtered_posts(Some("missing"), None, 20, 0)
            .await?
            .is_empty()
    );
    Ok(())
}
