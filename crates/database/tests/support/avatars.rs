use anyhow::Result;
use rosetta_database::{AuthorKey, Database, ProfileConflict, Role, avatar_path};

pub fn v11(pg: bool) -> String {
    [
        super::titles::base_v10(pg).as_str(),
        include_str!("../../migrations/0011_titles.sql"),
        "UPDATE users SET avatar='/media/avatars/1_20260101000000.jpg', avatar_source='custom';
         CREATE INDEX user_avatars_url ON posts(slug);",
    ]
    .join("\n")
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let mut p = db.user_profile(1).await?.unwrap();
    assert_eq!(
        p.avatar.as_deref(),
        Some("/media/avatars/1_20260101000000.jpg")
    );
    assert!(
        db.author(AuthorKey::Id(1), Some(&p.user))
            .await?
            .unwrap()
            .resolved_avatar_url
            .is_none()
    );
    let path = avatar_path(1);
    assert!(db.stage_avatar(&p.user, &path, b"jpeg").await?);
    p.avatar = Some(path.clone());
    let saved = db.save_profile(&p).await?.unwrap();
    assert_eq!(saved.user.version, p.user.version + 1);
    assert_eq!(saved.user.session_version, p.user.session_version);
    drop(db);
    let db = Database::connect(url).await?;
    assert!(db.user_profile(1).await?.unwrap() == saved);
    assert!(db.avatar_image(&path, None).await?.is_none());
    assert_eq!(
        db.avatar_image(&path, Some(&saved.user)).await?.unwrap(),
        b"jpeg"
    );
    let mut prefs = db.preferences(1).await?;
    assert!(!prefs.privacy.public_profile);
    prefs.privacy.public_profile = true;
    db.save_preferences(1, &prefs).await?.unwrap();
    assert_eq!(db.avatar_image(&path, None).await?.unwrap(), b"jpeg");
    Ok(())
}

pub async fn changes(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notebook", "owner", "fixture").await?;
    let other = Database::connect(url).await?;
    let user = db
        .create_user("member", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    let mut p = db.user_profile(user.id).await?.unwrap();
    let owner = db.user(1).await?.unwrap();
    let first = avatar_path(1);
    let next = avatar_path(2);
    let last = avatar_path(3);
    assert!(db.stage_avatar(&user, &first, b"one").await?);
    assert!(db.avatar_image(&first, Some(&owner)).await?.is_none());
    assert_eq!(db.avatar_image(&first, Some(&user)).await?.unwrap(), b"one");
    p.avatar = Some(first.clone());
    let saved = db.save_profile(&p).await?.unwrap();
    assert_eq!(other.avatar_image(&first, None).await?.unwrap(), b"one");
    assert!(db.stage_avatar(&user, &next, b"two").await?);
    assert!(db.stage_avatar(&user, &last, b"three").await?);
    assert!(db.avatar_image(&next, Some(&user)).await?.is_none());
    let mut attempt = saved.clone();
    attempt.user.nickname = Some("rollback".into());
    attempt.avatar = Some(next);
    assert!(matches!(
        db.save_profile(&attempt).await?,
        Err(ProfileConflict::Avatar)
    ));
    assert!(db.user_profile(user.id).await?.unwrap() == saved);
    assert_eq!(db.avatar_image(&first, None).await?.unwrap(), b"one");
    attempt.avatar = Some(last.clone());
    let (a, b) = tokio::join!(db.save_profile(&attempt), other.save_profile(&attempt));
    assert!(matches!(
        (a?, b?),
        (Ok(_), Err(ProfileConflict::Stale)) | (Err(ProfileConflict::Stale), Ok(_))
    ));
    assert!(db.avatar_image(&first, Some(&user)).await?.is_none());
    assert_eq!(db.avatar_image(&last, None).await?.unwrap(), b"three");
    let mut p = db.user_profile(user.id).await?.unwrap();
    p.avatar = None;
    let mut p = db.save_profile(&p).await?.unwrap();
    assert!(db.avatar_image(&last, Some(&user)).await?.is_none());
    p.avatar = Some(last);
    assert!(matches!(
        db.save_profile(&p).await?,
        Err(ProfileConflict::Avatar)
    ));
    p.avatar = None;
    p.user.is_banned = true;
    db.save_profile(&p).await?.unwrap();
    assert!(!db.stage_avatar(&user, &first, b"revoked").await?);
    Ok(())
}
