use anyhow::Result;
use rosetta_database::{
    Database, DraftInput,
    FavoriteAction::{self, Add, Remove},
    FavoriteChange::*,
    FavoriteEdit,
    ReadingTarget::{Id, Slug},
    Role,
};

const SAVE: FavoriteAction<'static> = Add {
    note: Some("private"),
    folder_id: None,
};

pub async fn concurrent(url: &str) -> Result<()> {
    let a = Database::connect(url).await?;
    a.install("Site", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let owner = a.user(1).await?.unwrap();
    let mut reader = b
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    a.publish("first", "First", "public").await?;
    let first = Slug("first", None);
    let mut previous = 0;
    for _ in 0..8 {
        let (x, y) = tokio::try_join!(
            a.change_favorite(&reader, Id(1), SAVE),
            b.change_favorite(&reader, first, SAVE)
        )?;
        assert!(matches!((x, y), (Added, Duplicate) | (Duplicate, Added)));
        let page = b.favorites(&reader, 1, 20, None).await?;
        assert_eq!((page.items.len(), page.total), (1, 1));
        let record = &page.items[0];
        assert!(record.id > previous);
        previous = record.id;
        let checks = b.favorite_ids(&reader, &[1, 1, 0, -1, i64::MAX]).await?;
        assert_eq!(checks.into_iter().collect::<Vec<_>>(), [(1, record.id)]);
        assert_eq!(
            a.change_favorite(
                &reader,
                first,
                Add {
                    note: None,
                    folder_id: None
                }
            )
            .await?,
            Duplicate
        );
        let again = a.favorites(&reader, 1, 20, None).await?;
        assert_eq!(again.items[0].created_at, record.created_at);
        assert_eq!(again.items[0].note.as_deref(), Some("private"));
        assert!(a.favorite_ids(&owner, &[1]).await?.is_empty());
        assert_eq!(a.change_favorite(&owner, Id(1), Remove).await?, NotSaved);
        let (x, y) = tokio::try_join!(
            a.change_favorite(&reader, Id(1), Remove),
            b.change_favorite(&reader, first, Remove)
        )?;
        assert!(matches!((x, y), (Removed, NotSaved) | (NotSaved, Removed)));
    }
    let (x, y) = tokio::try_join!(
        a.change_favorite(&reader, first, SAVE),
        b.change_favorite(&owner, Id(1), SAVE)
    )?;
    assert_eq!((x, y), (Added, Added));
    assert_ne!(
        a.favorite_ids(&owner, &[1]).await?,
        a.favorite_ids(&reader, &[1]).await?
    );
    assert_eq!(a.liked_posts(&reader, 1, 20).await?.total, 0);
    assert_eq!(a.reading_history(&reader, 1, 20).await?.total, 0);
    let (head, state) = a.article_for_reader("first", &reader).await?.unwrap();
    assert!(state.favorited && !state.liked && head.likes_count == 0);
    reader.is_active = false;
    let inactive = b.change_access(&reader).await?.unwrap();
    let active = b
        .change_access(&rosetta_database::User {
            is_active: true,
            ..inactive
        })
        .await?
        .unwrap();
    assert!(a.favorite_ids(&reader, &[1]).await?.is_empty());
    assert_eq!(a.favorites(&reader, 1, 20, None).await?.total, 0);
    assert_eq!(a.change_favorite(&reader, Id(1), Remove).await?, NotSaved);
    assert_eq!(a.change_favorite(&reader, first, SAVE).await?, MissingPost);
    let id = a.favorites(&active, 1, 20, None).await?.items[0].id;
    assert!(a.update_favorite_note(&reader, 1, None).await?.is_none());
    assert_eq!(a.remove_favorite_by_id(&reader, id).await?, NotSaved);
    assert!(
        !a.edit_visible_favorite(&reader, id, FavoriteEdit::Remove, |_, _, _, _| true)
            .await?
    );
    assert_eq!(a.favorites(&active, 1, 20, None).await?.total, 1);
    Ok(())
}

pub async fn notes(url: &str) -> Result<()> {
    let a = Database::connect(url).await?;
    a.install("Site", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let u = a.user(1).await?.unwrap();
    let other = a
        .create_user("second", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    a.publish("2", "First", "Article").await?;
    a.publish("1", "Second", "Different").await?;
    assert_eq!(a.change_favorite(&u, Id(2), SAVE).await?, Added);
    let first = a.favorites(&u, 1, 1, None).await?.items.remove(0);
    assert_ne!(first.id, first.post_id);
    assert!(
        b.update_favorite_note(&other, 2, Some("foreign"))
            .await?
            .is_none()
    );
    assert_eq!(b.remove_favorite_by_id(&other, first.id).await?, NotSaved);
    assert_eq!(a.change_favorite(&other, Id(2), SAVE).await?, Added);
    let (x, y) = tokio::try_join!(
        a.update_favorite_note(&u, 2, Some("one")),
        b.update_favorite_note(&u, 2, Some("two"))
    )?;
    for (result, note) in [(x, "one"), (y, "two")] {
        let row = result.unwrap();
        assert_eq!((row.id, row.post_id, row.user_id), (first.id, 2, u.id));
        assert_eq!(row.created_at, first.created_at);
        assert_eq!(row.note.as_deref(), Some(note));
    }
    a.update_favorite_note(&u, 2, Some("")).await?;
    let current = |slug: &str, generation, note: Option<&str>, _| {
        slug == first.slug && generation == first.generation && note == Some("")
    };
    let (x, y) = tokio::try_join!(
        a.edit_visible_favorite(&u, first.id, FavoriteEdit::Note(None), current),
        b.edit_visible_favorite(&u, first.id, FavoriteEdit::Note(Some("new")), current)
    )?;
    assert_ne!(x, y);
    let stored = b.favorites(&u, 1, 1, None).await?.items.remove(0);
    assert_eq!(stored.note.as_deref(), if x { None } else { Some("new") });
    assert!(
        !a.edit_visible_favorite(&u, first.id, FavoriteEdit::Remove, current)
            .await?
    );
    let (x, y) = tokio::try_join!(
        a.remove_favorite_by_id(&u, first.id),
        b.remove_favorite_by_id(&u, first.id)
    )?;
    assert!(matches!((x, y), (Removed, NotSaved) | (NotSaved, Removed)));
    assert_eq!(a.change_favorite(&u, Id(2), SAVE).await?, Added);
    assert!(
        !a.edit_visible_favorite(&u, first.id, FavoriteEdit::Remove, |_, _, _, _| true)
            .await?
    );
    let saved = b.favorites(&u, 1, 1, None).await?.items.remove(0);
    let trash = a.trash_post("1", None).await?.unwrap();
    assert!(
        a.update_favorite_note(&u, 2, Some("stale"))
            .await?
            .is_none()
    );
    assert!(
        !a.edit_visible_favorite(&u, saved.id, FavoriteEdit::Remove, |_, _, _, _| true)
            .await?
    );
    assert_eq!(b.remove_favorite_by_id(&other, saved.id).await?, NotSaved);
    assert_eq!(b.remove_favorite_by_id(&u, saved.id).await?, Removed);
    a.restore_trash(trash).await?.unwrap();
    assert_eq!(a.favorites(&u, 1, 20, None).await?.total, 0);
    let kept = b.favorites(&other, 1, 1, None).await?.items.remove(0);
    assert_eq!(kept.note.as_deref(), Some("private"));
    assert!(a.withdraw("1", "base", None).await?);
    let edited = a
        .update_favorite_note(&other, kept.post_id, Some("withdrawn"))
        .await?
        .unwrap();
    assert_eq!(edited.id, kept.id);
    assert_eq!(edited.note.as_deref(), Some("withdrawn"));
    assert!(
        !a.edit_visible_favorite(&other, kept.id, FavoriteEdit::Note(None), |_, _, _, _| true)
            .await?
    );
    assert_eq!(b.remove_favorite_by_id(&other, kept.id).await?, Removed);
    Ok(())
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let u = db.user(1).await?.unwrap();
    db.publish("same", "Original", "Public").await?;
    let old = Slug(
        "same",
        Some(db.article_head("same").await?.unwrap().generation),
    );
    assert_eq!(db.change_favorite(&u, old, SAVE).await?, Added);
    let saved = db.favorites(&u, 1, 1, None).await?.items.remove(0);
    let trash = db.trash_post("same", None).await?.unwrap();
    assert_eq!(db.favorites(&u, 1, 20, None).await?.total, 0);
    db.publish("same", "Replacement", "Other").await?;
    assert!(db.favorite_ids(&u, &[saved.post_id]).await?.is_empty());
    assert_eq!(db.change_favorite(&u, old, Remove).await?, MissingPost);
    let current = Slug("same", None);
    assert_eq!(db.change_favorite(&u, current, SAVE).await?, Added);
    assert!(db.restore_trash(trash).await.is_err());
    assert_ne!(db.favorites(&u, 1, 1, None).await?.items[0].id, saved.id);
    let other = db.trash_post("same", None).await?.unwrap();
    assert!(db.purge_trash(other).await?);
    db.publish("anchor", "Anchor", "Post").await?;
    db.restore_trash(trash).await?.unwrap();
    let restored = db.favorites(&u, 1, 20, None).await?;
    assert_eq!(restored.total, 1);
    let item = &restored.items[0];
    assert_ne!(item.post_id, saved.post_id);
    assert_eq!(item.id, saved.id);
    assert_eq!(item.created_at, saved.created_at);
    assert_eq!(item.note, saved.note);
    assert_eq!(item.title, "Original");
    assert_eq!(
        db.favorite_ids(&u, &[item.post_id]).await?[&item.post_id],
        saved.id
    );
    assert_eq!(db.change_favorite(&u, old, Remove).await?, MissingPost);
    let draft = DraftInput {
        slug: "future",
        title: "Future",
        body: "Text",
        base_version: None,
        category: None,
        tags: &[],
    };
    let v = db.save_draft(draft.clone(), None).await?.unwrap();
    assert_eq!(
        db.change_favorite(&u, Slug("future", None), SAVE).await?,
        MissingPost
    );
    db.publish_draft_at(draft, v, Some("2099-01-01T00:00:00.000000000Z"))
        .await?;
    assert_eq!(
        db.change_favorite(&u, Slug("future", None), SAVE).await?,
        MissingPost
    );
    assert!(db.withdraw("same", "base", None).await?);
    assert_eq!(
        db.change_favorite(&u, Id(item.post_id), SAVE).await?,
        MissingPost
    );
    assert_eq!(db.favorites(&u, 1, 1, None).await?.total_pages, 0);
    assert_eq!(
        db.favorite_ids(&u, &[item.post_id]).await?[&item.post_id],
        saved.id
    );
    assert_eq!(
        db.change_favorite(&u, Id(item.post_id), Remove).await?,
        Removed
    );
    assert!(db.favorite_ids(&u, &[item.post_id]).await?.is_empty());
    Ok(())
}

pub async fn folders(url: &str) -> Result<()> {
    use rosetta_database::{Filing, FolderEdit, FolderUpdate};
    let a = Database::connect(url).await?;
    a.install("Site", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let u = a.user(1).await?.unwrap();
    let other = b
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    for slug in ["one", "two", "three"] {
        a.publish(slug, slug, "text").await?;
    }
    let first = a
        .create_favorite_folder(&u, "a", Some("private"), true)
        .await?
        .unwrap();
    let next = a
        .create_favorite_folder(&u, "b", None, false)
        .await?
        .unwrap();
    let foreign = b
        .create_favorite_folder(&other, "a", None, true)
        .await?
        .unwrap();
    assert_eq!(
        a.change_favorite(
            &u,
            Id(2),
            Add {
                folder_id: Some(foreign),
                note: None
            }
        )
        .await?,
        MissingFolder
    );
    for id in [2, 1, 3] {
        assert_eq!(
            a.change_favorite(
                &u,
                Id(id),
                Add {
                    folder_id: Some(first),
                    note: Some("keep")
                }
            )
            .await?,
            Added
        );
    }
    let record = a.favorites(&u, 3, 1, Some(first)).await?.items.remove(0);
    assert_ne!(record.id, record.post_id);
    let dirs = b.favorite_folders(&u).await?;
    assert_eq!(dirs.len(), 2);
    assert_eq!(
        (dirs[0].id, dirs[0].count, dirs[1].id, dirs[1].count),
        (next, 0, first, 3)
    );
    assert_eq!(a.favorites(&u, 1, 2, Some(first)).await?.total_pages, 2);
    assert_eq!(a.favorites(&u, 1, 1, Some(0)).await?.total, 3);
    assert_eq!(b.favorites(&other, 1, 1, Some(first)).await?.total, 0);
    assert!(
        !a.edit_favorite_folder(&other, first, FolderEdit::Delete, |_| true)
            .await?
    );
    assert_eq!(
        b.move_favorite_by_post(&u, 2, Some(foreign)).await?,
        Filing::MissingFolder
    );
    assert_eq!(
        a.update_favorite_by_id(&u, record.id, Some(foreign), Some("wrong"))
            .await?,
        Filing::MissingFolder
    );
    assert_eq!(
        a.update_favorite_by_id(&other, record.id, Some(foreign), Some("wrong"))
            .await?,
        Filing::MissingFavorite
    );
    let rename = |name| {
        FolderEdit::Update(FolderUpdate {
            name: Some(name),
            ..Default::default()
        })
    };
    let (x, y) = tokio::try_join!(
        a.edit_favorite_folder(&u, first, rename("x"), |n| n == "a"),
        b.edit_favorite_folder(&u, first, rename("y"), |n| n == "a")
    )?;
    assert_ne!(x, y);
    assert_eq!(
        b.favorite_folders(&u).await?[1].description.as_deref(),
        Some("private")
    );
    let (x, y) = tokio::try_join!(
        a.move_favorite_by_post(&u, 2, Some(first)),
        b.move_favorite_by_post(&u, 2, Some(next))
    )?;
    for (res, id) in [(x, first), (y, next)] {
        let Filing::Saved(row) = res else {
            panic!("move should succeed")
        };
        assert_eq!(row.folder_id, Some(id));
        assert_eq!(row.note.as_deref(), Some("keep"));
        assert_eq!(row.created_at, record.created_at);
    }
    for _ in 0..5 {
        let folder = a
            .create_favorite_folder(&u, "race", None, false)
            .await?
            .unwrap();
        a.move_favorite_by_post(&u, 2, None).await?;
        let (moved, deleted) = tokio::try_join!(
            a.move_favorite_by_post(&u, 2, Some(folder)),
            b.edit_favorite_folder(&u, folder, FolderEdit::Delete, |_| true)
        )?;
        assert!(deleted && matches!(moved, Filing::Saved(_) | Filing::MissingFolder));
        let current = b.favorites(&u, 3, 1, None).await?.items.remove(0);
        assert_eq!(current.folder_id, None);
        assert_eq!(current.note, record.note);
        assert_eq!(current.id, record.id);
    }
    a.move_favorite_by_post(&u, 2, Some(first)).await?;
    let trash = a.trash_post("two", None).await?.unwrap();
    assert_eq!(a.favorite_folders(&u).await?[1].count, 3);
    assert_eq!(a.favorites(&u, 1, 1, Some(first)).await?.total, 2);
    assert_eq!(
        b.move_favorite_by_post(&u, 2, None).await?,
        Filing::MissingFavorite
    );
    assert_eq!(
        a.update_favorite_by_id(&u, record.id, None, Some("saved"))
            .await?,
        Filing::Saved(())
    );
    assert!(
        a.edit_favorite_folder(&u, first, FolderEdit::Delete, |_| true)
            .await?
    );
    a.restore_trash(trash).await?.unwrap();
    let page = b.favorites(&u, 1, 3, None).await?;
    assert_eq!(page.total, 3);
    assert!(page.items.iter().all(|row| row.folder_id.is_none()));
    assert_eq!(page.items[2].note.as_deref(), Some("saved"));
    assert_eq!(page.items[2].created_at, record.created_at);
    let mut reader = other.clone();
    reader.is_active = false;
    a.change_access(&reader).await?.unwrap();
    assert!(b.favorite_folders(&other).await?.is_empty());
    assert!(
        b.create_favorite_folder(&other, "n", None, false)
            .await?
            .is_none()
    );
    assert!(
        !b.edit_favorite_folder(&other, foreign, FolderEdit::Delete, |_| true)
            .await?
    );
    Ok(())
}
