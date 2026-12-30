use anyhow::Result;
use rosetta_database::{
    AuthorKey, Database, ProfileConflict,
    ProfileImage::{Avatar, Cover},
    Role,
};

pub fn v12(pg: bool) -> String {
    let bytes = if pg {
        "decode('abcd','hex')"
    } else {
        "X'abcd'"
    };
    [
        super::titles::base_v10(pg).as_str(),
        include_str!("../../migrations/0011_titles.sql"),
        include_str!("../../migrations/0012_avatars.sql"),
        &format!(
            "UPDATE users SET avatar='{}',avatar_source='custom',cover_image='{}';
          INSERT INTO user_avatars VALUES (1,FALSE,'{}',{bytes}), (1,TRUE,'{}',{bytes});
          CREATE INDEX user_covers_url ON posts(slug);",
            Avatar.path(1),
            Cover.path(4),
            Avatar.path(1),
            Avatar.path(2)
        ),
    ]
    .join("\n")
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let mut p = db.user_profile(1).await?.unwrap();
    let owner = &p.user.clone();
    assert_eq!(p.cover_image, Some(Cover.path(4)));
    assert_eq!(p.avatar, Some(Avatar.path(1)));
    assert!(db.saved_images(1).await?.cover.is_none());
    let hidden = db.author(AuthorKey::Id(1), Some(owner)).await?.unwrap();
    assert!(hidden.cover_image.is_none());
    assert_eq!(hidden.resolved_avatar_url, p.avatar);
    // A local-looking legacy value without a matching record stays private
    // and does not prevent unrelated edits or silently claim an upload.
    p.bio = Some("updated".into());
    p = db.save_profile(&p).await?.unwrap();
    let path = Cover.path(3);
    assert!(db.stage_image(Cover, owner, &path, b"cover").await?);
    p.cover_image = Some(path.clone());
    let saved = db.save_profile(&p).await?.unwrap();
    assert_eq!(saved.user.version, owner.version + 2);
    assert_eq!(saved.user.session_version, owner.session_version);
    drop(db);
    let db = Database::connect(url).await?;
    assert!(db.user_profile(1).await?.unwrap() == saved);
    for n in [1, 2] {
        assert_eq!(
            db.avatar_image(&Avatar.path(n), Some(owner))
                .await?
                .unwrap(),
            [0xab, 0xcd]
        );
    }
    assert!(db.profile_image(Cover, &path, None).await?.is_none());
    assert_eq!(
        db.profile_image(Cover, &path, Some(owner)).await?.unwrap(),
        b"cover"
    );
    let mut prefs = db.preferences(1).await?;
    assert!(!prefs.privacy.public_profile);
    prefs.privacy.public_profile = true;
    db.save_preferences(1, &prefs).await?.unwrap();
    assert_eq!(
        db.author(AuthorKey::Id(1), None)
            .await?
            .unwrap()
            .cover_image,
        Some(path.clone())
    );
    assert_eq!(
        db.profile_image(Cover, &path, None).await?.unwrap(),
        b"cover"
    );
    assert!(db.avatar_image(&Avatar.path(2), None).await?.is_none());
    Ok(())
}

pub async fn changes(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Journal", "owner", "fixture").await?;
    let other = Database::connect(url).await?;
    let user = db
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    let id = user.id;
    let mut p = db.user_profile(id).await?.unwrap();
    let (a, c) = (Avatar.path(1), Cover.path(1));
    assert!(db.stage_image(Cover, &user, &a, b"bad").await.is_err());
    assert!(db.stage_image(Avatar, &user, &c, b"bad").await.is_err());
    db.stage_avatar(&user, &a, b"A").await?;
    db.stage_image(Cover, &user, &c, b"C").await?;
    p.avatar = Some(a.clone());
    p.cover_image = Some(c.clone());
    let saved = db.save_profile(&p).await?.unwrap();
    let (a2, c2, c3) = (Avatar.path(2), Cover.path(2), Cover.path(3));
    db.stage_avatar(&user, &a2, b"B").await?;
    db.stage_image(Cover, &user, &c2, b"D").await?;
    db.stage_image(Cover, &user, &c3, b"E").await?;
    assert!(!db.discard_image(Cover, id, &a2).await?);
    assert!(!db.discard_avatar(id, &c3).await?);
    let mut both = saved.clone();
    both.avatar = Some(a2.clone());
    both.cover_image = Some(c2);
    both.user.nickname = Some("rolled back".into());
    assert!(matches!(
        db.save_profile(&both).await?,
        Err(ProfileConflict::Cover)
    ));
    assert!(db.user_profile(id).await?.unwrap() == saved);
    assert_eq!(db.avatar_image(&a, None).await?.unwrap(), b"A");
    assert_eq!(db.profile_image(Cover, &c, None).await?.unwrap(), b"C");
    assert!(db.avatar_image(&a2, None).await?.is_none());
    assert_eq!(db.avatar_image(&a2, Some(&user)).await?.unwrap(), b"B");
    let mut change = saved;
    change.cover_image = Some(c3.clone());
    let (x, y) = tokio::join!(db.save_profile(&change), other.save_profile(&change));
    assert!(matches!(
        (x?, y?),
        (Ok(_), Err(ProfileConflict::Stale)) | (Err(ProfileConflict::Stale), Ok(_))
    ));
    assert!(db.profile_image(Cover, &c, Some(&user)).await?.is_none());
    assert_eq!(db.profile_image(Cover, &c3, None).await?.unwrap(), b"E");
    let mut next = db.user_profile(id).await?.unwrap();
    next.avatar = Some(a2.clone());
    let mut next = db.save_profile(&next).await?.unwrap();
    assert_eq!(db.profile_image(Cover, &c3, None).await?.unwrap(), b"E");
    next.cover_image = None;
    let mut next = db.save_profile(&next).await?.unwrap();
    assert!(db.profile_image(Cover, &c3, Some(&user)).await?.is_none());
    assert_eq!(db.avatar_image(&a2, None).await?.unwrap(), b"B");
    next.user.is_active = false;
    db.save_profile(&next).await?.unwrap();
    assert!(!db.stage_image(Cover, &user, &c3, b"inactive").await?);
    Ok(())
}
