use anyhow::Result;
use rosetta_database::{
    Database, DraftInput, Role, UserFilter,
    batch::{Change, Filter},
};

pub async fn directory(db: &Database) -> Result<()> {
    for (name, role, active) in [
        ("A_%東京", Role::Admin, true),
        ("aBz東京", Role::Admin, true),
        ("a_%東京2", Role::Editor, true),
        ("A_%東京3", Role::Admin, true),
        ("a_%東京4", Role::Admin, false),
        ("A_%東京5", Role::Admin, true),
        ("unrelated", Role::Admin, true),
    ] {
        db.create_user(name, "fixture", role, active)
            .await?
            .unwrap();
    }
    let mut banned = db.user(7).await?.unwrap();
    banned.is_banned = true;
    db.change_access(&banned).await?;
    let filter = || UserFilter {
        search: "a_%東",
        is_staff: Some(true),
        is_superuser: Some(false),
        is_active: Some(true),
        is_banned: Some(false),
        ..Default::default()
    };
    for (offset, expected) in [(0, Some(5)), (1, Some(2)), (2, None)] {
        let (rows, count) = db.user_directory(filter(), 1, offset).await?;
        assert_eq!(count, 2);
        assert_eq!(rows.first().map(|u| u.id), expected);
    }
    let (editors, total) = db
        .user_directory(
            UserFilter {
                role: Some(Role::Editor),
                ..Default::default()
            },
            10,
            0,
        )
        .await?;
    assert_eq!((editors[0].id, total), (4, 1));
    let (rows, total) = db
        .user_directory(
            UserFilter {
                is_superuser: Some(true),
                is_staff: Some(false),
                ..Default::default()
            },
            10,
            0,
        )
        .await?;
    assert!(rows.is_empty() && total == 0);
    Ok(())
}

pub async fn reset(db: &Database) -> Result<()> {
    let mut owner = db.user(1).await?.unwrap();
    owner.role = Role::Subscriber;
    assert!(!db.reset_password(&owner, "invalid").await?);
    assert_eq!(db.user(1).await?.unwrap().version, 1);
    let mut target = db
        .create_user("disabled", "fixture", Role::Author, false)
        .await?
        .unwrap();
    let before = target.clone();
    target.is_banned = true;
    let target = db.change_access(&target).await?.unwrap();
    assert!(!db.reset_password(&before, "stale").await?);
    let (one, two) = tokio::join!(
        db.reset_password(&target, "one"),
        db.reset_password(&target, "two")
    );
    let one = one?;
    assert_ne!(one, two?);
    let after = db.user(target.id).await?.unwrap();
    assert_eq!(after.version, target.version + 1);
    assert_eq!(after.role, Role::Author);
    assert!(!after.is_active && after.is_banned);
    assert!(db.password_hash(&after.username).await?.unwrap() == if one { "one" } else { "two" });
    Ok(())
}

pub async fn permissions(db: &Database) -> Result<()> {
    let owner = db.user(1).await?.unwrap();
    assert_eq!(owner.role, Role::SuperAdmin);
    assert!(owner.enabled());
    let mut user = db
        .create_user("manager", "fixture", Role::Admin, true)
        .await?
        .unwrap();
    assert!(user.role.staff() && user.enabled());
    assert!(
        db.create_user("manager", "fixture", Role::Subscriber, true)
            .await?
            .is_none()
    );
    let mut other = user.clone();
    other.role = Role::Editor;
    user.is_banned = true;
    let (left, right) = tokio::join!(db.change_access(&user), db.change_access(&other));
    assert_ne!(left?.is_some(), right?.is_some());
    let changed = db.user(user.id).await?.unwrap();
    assert_eq!(changed.version, 2);
    assert!(!db.change_password(&user, "outdated").await?);
    assert!(db.change_password(&changed, "updated").await?);
    assert_eq!(db.user(user.id).await?.unwrap().version, 3);
    assert_eq!(db.user(1).await?.unwrap().version, owner.version);
    Ok(())
}

pub async fn authorship(db: &Database) -> Result<()> {
    let id = db
        .create_user("writer", "fixture", Role::Admin, true)
        .await?
        .unwrap()
        .id;
    let scope = Some(id);
    db.publish("owned", "Owner", "Public").await?;
    db.publish_as(id, "direct", "Direct", "Body", None, None)
        .await?;
    assert_eq!(db.post_count_for(scope).await?, 1);
    let input = DraftInput {
        slug: "direct",
        title: "Edit",
        body: "Body",
        base_version: Some("hash"),
        category: None,
        tags: &[],
    };
    // The owner saves a draft against another author's published version.
    let v = db.save_draft_as(1, input.clone(), None).await?.unwrap();
    assert_eq!(db.draft_count_for(scope).await?, 1);
    db.publish_draft(input.clone(), v).await?;
    let first = DraftInput {
        slug: "scheduled",
        base_version: None,
        ..input
    };
    let v = db.save_draft_as(id, first.clone(), None).await?.unwrap();
    let at = "2096-02-29T23:59:59.125000000Z";
    let v = db.schedule_draft("scheduled", v, Some(at)).await?.unwrap();
    assert_eq!(db.scheduled_for(scope, 1, 0).await?.len(), 1);
    assert!(db.scheduled_for(Some(1), 1, 0).await?.is_empty());
    assert!(db.publish_draft_at(first.clone(), v, Some(at)).await?);
    let batch = DraftInput {
        slug: "bulk",
        ..first
    };
    db.save_draft_as(id, batch, None).await?;
    let row = db
        .management_posts_for(scope, Filter::Drafts, 1, 0)
        .await?
        .pop()
        .unwrap();
    assert_eq!(row.author_id, id);
    let draft = db.draft("bulk").await?.unwrap();
    assert!(db.apply_batch(&[(&row, Change::Publish(draft))]).await?);
    // The future-dated row has an author, but must not enter a public page.
    let public = db.filtered_posts_for(scope, None, None, 3, 0).await?;
    let mut slugs: Vec<_> = public.iter().map(|post| post.slug.as_str()).collect();
    slugs.sort_unstable();
    assert_eq!(slugs, ["bulk", "direct"]);
    let second = db.filtered_posts_for(scope, None, None, 2, 1).await?;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].slug, public[1].slug);
    for slug in ["direct", "scheduled", "bulk"] {
        assert_eq!(db.article_author(slug).await?, scope);
        let entry = db.trash_post(slug, None).await?.unwrap();
        assert_eq!(db.trash_count_for(Some(1)).await?, 0);
        assert!(!db.purge_trash_for(Some(1), entry).await?);
        assert_eq!(db.empty_trash_for(Some(1), entry).await?, 0);
        assert!(db.restore_trash_for(Some(1), entry).await?.is_none());
        assert_eq!(
            db.restore_trash_for(scope, entry).await?.as_deref(),
            Some(slug)
        );
        assert_eq!(db.article_author(slug).await?, scope);
    }
    assert_eq!(db.post_count_for(scope).await?, 2);
    Ok(())
}

pub async fn profiles(db: &Database) -> Result<()> {
    use rosetta_database::ProfileConflict;
    for name in ["one", "two", "third"] {
        db.create_user(name, "fixture", Role::Author, true)
            .await?
            .unwrap();
    }
    let mut a = db.user_profile(2).await?.unwrap();
    let mut b = db.user_profile(3).await?.unwrap();
    a.user.email = Some("Case_%@example.test".into());
    a.user.nickname = Some("同名".into());
    b.user.nickname = a.user.nickname.clone();
    b.user.email = a.user.email.clone();
    b.user.is_banned = true;
    let (first, second) = tokio::join!(db.save_profile(&a), db.save_profile(&b));
    let (winner, mut loser) = match (first?, second?) {
        (Ok(w), Err(ProfileConflict::Email)) => (w, b),
        (Err(ProfileConflict::Email), Ok(w)) => (w, a),
        _ => anyhow::bail!("expected one committed email"),
    };
    let unchanged = db.user(loser.user.id).await?.unwrap();
    assert_eq!((unchanged.version, unchanged.session_version), (1, 1));
    assert!(!unchanged.is_banned && unchanged.nickname.is_none());
    assert_eq!(
        winner.user.session_version,
        if winner.user.is_banned { 2 } else { 1 }
    );
    loser.user.email = Some("case_%@example.test".into());
    loser.user.username = winner.user.username.clone();
    assert!(matches!(
        db.save_profile(&loser).await?,
        Err(ProfileConflict::Username)
    ));
    loser.user.username = unchanged.username;
    loser.github = Some("https://github.com/ExampleDev".into());
    loser.qq = Some("7654321".into());
    let saved = db.save_profile(&loser).await?.ok().unwrap();
    assert!(matches!(
        db.save_profile(&loser).await?,
        Err(ProfileConflict::Stale)
    ));
    assert_eq!(saved.user.version, 2);
    for key in ["同名", "CASE_%@example", "_%"] {
        let filter = UserFilter {
            search: key,
            ..Default::default()
        };
        let (page, total) = db.user_directory(filter, 1, 1).await?;
        assert_eq!((page[0].id, total), (2, 2));
    }
    for key in ["exampledev", "65432"] {
        let (page, total) = db
            .user_directory(
                UserFilter {
                    search: key,
                    ..Default::default()
                },
                1,
                0,
            )
            .await?;
        assert_eq!((page[0].id, total), (saved.user.id, 1));
    }
    let (_, total) = db
        .user_directory(
            UserFilter {
                search: "同名",
                role: Some(Role::Author),
                is_banned: Some(false),
                ..Default::default()
            },
            1,
            1,
        )
        .await?;
    assert_eq!(total, 1);
    let mut root = db.user_profile(1).await?.unwrap();
    root.user.is_active = false;
    assert!(db.save_profile(&root).await?.is_err());
    Ok(())
}

pub async fn profile_race(db: &Database) -> Result<()> {
    let mut left = db.user_profile(1).await?.unwrap();
    left.bio = Some("A".into());
    let mut right = left.clone();
    right.bio = Some("B".into());
    let (a, b) = tokio::join!(db.save_profile(&left), db.save_profile(&right));
    let a = a?;
    let b = b?;
    assert_ne!(a.is_ok(), b.is_ok());
    let saved = db.user_profile(1).await?.unwrap();
    assert_eq!(saved.bio, if a.is_ok() { left.bio } else { right.bio });
    assert_eq!((saved.user.version, saved.user.session_version), (2, 1));
    assert!(!db.change_password(&left.user, "outdated").await?);
    assert!(db.change_password(&saved.user, "updated").await?);
    let after = db.user(1).await?.unwrap();
    assert_eq!((after.version, after.session_version), (3, 2));
    Ok(())
}

pub async fn preference_race(db: &Database) -> Result<()> {
    let mut a = db.preferences(1).await?;
    assert_eq!(a.version, 0);
    assert!(!a.privacy.show_email && a.privacy.show_social_links);
    for version in [0, 1] {
        let mut b = a.clone();
        a.privacy.show_email = !a.privacy.show_email;
        b.privacy.show_social_links = !b.privacy.show_social_links;
        let (r, s) = tokio::join!(db.save_preferences(1, &a), db.save_preferences(1, &b));
        a = match (r?, s?) {
            (Some(winner), None) | (None, Some(winner)) => winner,
            _ => panic!("two writes for version {version} must have one winner"),
        };
        assert_eq!(a.version, version + 1);
        assert_eq!(a, db.preferences(1).await?);
    }
    let user = db.user(1).await?.unwrap();
    assert_eq!((user.version, user.session_version), (1, 1));
    Ok(())
}

pub async fn public_authors(db: &Database) -> Result<()> {
    use rosetta_database::AuthorKey::{Id, Username};
    let u = db
        .create_user("Writer", "fixture", Role::Admin, true)
        .await?
        .unwrap();
    let v = db
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    let mut p = db.user_profile(u.id).await?.unwrap();
    p.user.email = Some("author@example.test".into());
    p.github = Some("https://example.test/w".into());
    assert!(db.save_profile(&p).await?.is_ok());
    let public = db.author(Username("Writer"), None).await?.unwrap();
    assert!(public.created_at.as_deref().unwrap().ends_with('Z'));
    assert_eq!(public.github, p.github);
    assert_eq!(public.email.as_deref(), Some("***"));
    assert!(db.author(Username("writer"), None).await?.is_none());
    assert_eq!(
        db.author(Id(u.id), Some(&u)).await?.unwrap().email,
        p.user.email
    );
    db.publish("one", "One", "Body").await?;
    for slug in ["two", "three"] {
        db.publish_as(u.id, slug, "Title", "Body", None, None)
            .await?;
    }
    let (page, total) = db.authors(1, 0).await?;
    assert_eq!(
        (page.len(), total, page[0].id, page[0].post_count),
        (1, 2, u.id, Some(2))
    );
    assert_eq!(db.authors(1, 1).await?.0[0].id, 1);
    let mut prefs = db.preferences(u.id).await?;
    prefs.privacy.show_stats = false;
    prefs.privacy.show_social_links = false;
    prefs.privacy.show_email = true;
    prefs = db.save_preferences(u.id, &prefs).await?.unwrap();
    let public = db.author(Id(u.id), Some(&v)).await?.unwrap();
    assert!(public.posts_visible() && !public.stats_visible());
    assert_eq!(public.email, p.user.email);
    assert!(public.github.is_none());
    assert!(db.authors(1, 1).await?.0[0].post_count.is_none());
    prefs.privacy.show_posts = false;
    prefs = db.save_preferences(u.id, &prefs).await?.unwrap();
    let (page, total) = db.authors(1, 1).await?;
    assert!(page.is_empty() && total == 1);
    assert!(!db.author(Id(u.id), None).await?.unwrap().posts_visible());
    prefs.privacy.public_profile = false;
    db.save_preferences(u.id, &prefs).await?.unwrap();
    assert!(db.author(Id(u.id), Some(&v)).await?.is_none());
    assert!(db.author(Username("Writer"), None).await?.is_none());
    let staff = db.user(1).await?.unwrap();
    let author = db.author(Id(u.id), Some(&staff)).await?.unwrap();
    assert_eq!(author.github, p.github);
    assert!(author.posts_visible() && author.stats_visible());
    Ok(())
}

pub async fn upgraded_preferences(url: &str) -> Result<()> {
    use rosetta_database::AuthorKey::Id;
    let db = Database::connect(url).await?;
    assert!(db.author(Id(1), None).await?.is_none());
    let mut pref = db.preferences(1).await?;
    assert_eq!(pref.version, 1);
    assert!(!pref.privacy.public_profile && !pref.privacy.show_email);
    pref.privacy.public_profile = true;
    pref.notify_by_email = false;
    let saved = db.save_preferences(1, &pref).await?.unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.preferences(1).await?, saved);
    let author = db.author(Id(1), None).await?.unwrap();
    assert!(author.created_at.is_none());
    assert_eq!(author.email.as_deref(), Some("***"));
    assert_eq!(
        db.user(1).await?.unwrap().email.as_deref(),
        Some("before@example.test")
    );
    assert_eq!(db.article_author("notes").await?, Some(1));
    Ok(())
}
