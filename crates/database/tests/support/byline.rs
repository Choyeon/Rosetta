use anyhow::Result;
use rosetta_database::{Database, Role, TitleFields, avatar_path};

pub async fn visibility(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    let writer = db
        .create_user("editor", "fixture", Role::Admin, true)
        .await?
        .unwrap();
    let id = writer.id;
    assert!(reader.article_head("oak").await?.is_none());
    assert!(db.publish_as(id, "oak", "Oak", "Green", None, None).await?);
    let initial = reader.article_head("oak").await?.unwrap();
    assert_eq!(initial.author.as_ref().unwrap().id, id);
    let mut p = db.user_profile(id).await?.unwrap();
    p.user.email = Some("contact@example.test".into());
    p.bio = Some("private".into());
    p.cover_image = Some("/media/archive.jpg".into());
    p.avatar = Some("https://example.test/avatar.jpg".into());
    let mut p = db.save_profile(&p).await?.unwrap();
    let path = avatar_path(19);
    assert!(db.stage_avatar(&p.user, &path, b"synthetic").await?);
    assert_eq!(reader.article_head("oak").await?.unwrap(), initial);
    p.user.nickname = Some("New name".into());
    p.avatar = Some(path.clone());
    let saved = db.save_profile(&p).await?.unwrap();
    let title = db
        .save_title(
            None,
            TitleFields {
                name: [("ja".into(), "筆者".into())].into(),
                icon: None,
                description: None,
                color: "#abc".into(),
            },
        )
        .await?;
    db.assign_title(id, None, Some(title.badge.id), None)
        .await?;
    let visible = reader.article_head("oak").await?.unwrap();
    let a = visible.author.as_ref().unwrap();
    assert_eq!(a.nickname, saved.user.nickname);
    assert_eq!(a.resolved_avatar_url.as_deref(), Some(path.as_str()));
    assert_eq!(a.title.as_ref(), Some(&title.badge));

    let mut prefs = db.preferences(id).await?;
    prefs.privacy.show_posts = false;
    prefs.privacy.show_email = true;
    let mut prefs = db.save_preferences(id, &prefs).await?.unwrap();
    assert_eq!(reader.article_head("oak").await?.unwrap(), visible);
    prefs.privacy.public_profile = false;
    let mut prefs = db.save_preferences(id, &prefs).await?.unwrap();
    assert!(reader.article_head("oak").await?.unwrap().author.is_none());
    let reopened = Database::connect(url).await?;
    assert!(
        reopened
            .article_head("oak")
            .await?
            .unwrap()
            .author
            .is_none()
    );
    prefs.privacy.public_profile = true;
    db.save_preferences(id, &prefs).await?.unwrap();
    assert_eq!(reopened.article_head("oak").await?.unwrap(), visible);
    let mut user = db.user(id).await?.unwrap();
    for (active, banned) in [(false, false), (true, true), (true, false)] {
        user.is_active = active;
        user.is_banned = banned;
        user = db.change_access(&user).await?.unwrap();
        assert_eq!(
            reader.article_head("oak").await?.unwrap().author.is_some(),
            active && !banned
        );
    }
    db.delete_title(title.badge.id, None).await?;
    assert!(
        reader
            .article_head("oak")
            .await?
            .unwrap()
            .author
            .unwrap()
            .title
            .is_none()
    );
    assert!(db.withdraw("oak", "base", None).await?);
    assert!(reader.article_head("oak").await?.is_none());
    let draft = db.draft_version("oak").await?;
    assert!(db.trash_post("oak", draft).await?.is_some());
    assert!(db.publish("oak", "New", "Other").await?);
    let next = reader.article_head("oak").await?.unwrap();
    assert_ne!(next.generation, visible.generation);
    assert_eq!(next.author.unwrap().id, 1);
    Ok(())
}
