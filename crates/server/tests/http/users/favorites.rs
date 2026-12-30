use super::history::call;
use super::*;

const OLD: &str = "/api/favorites";
const NEW: &str = "/api/v1/favorites";
const CHECK: &str = "/api/favorites/check";
const REMOVE: &str = "/api/favorites/post/1";
const NOTE: &str = "/api/favorites/post/1/note";
const EDIT: &str = "/en/account/favorites/edit";

async fn change_note(c: &Client, path: &str, data: Value, expected: S) -> Value {
    let reply = c
        .request(Method::PATCH, path, Some(ORIGIN), Some(&data), expected)
        .await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    value(reply)
}

#[tokio::test]
async fn note_echo_and_record_deletion_distinguish_the_two_ids_and_require_ownership()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("2", "First", "Visible").await?;
    db.publish("1", "Second", "Elsewhere").await?;
    send(&owner, OLD, json!({"post_id":2}), S::OK).await;
    send(&reader, OLD, json!({"post_id":1}), S::OK).await;
    let row = &reader.data(NEW).await["items"][0];
    assert_eq!(row["id"], 2);
    let mut expected = json!({"post_id":1,"user_id":2,"id":2,"folder_id":null,
        "note":null,"created_at":row["created_at"]});
    for root in [OLD, NEW] {
        let path = format!("{root}/post/001.0/note");
        let record = format!("{root}/2");
        for (verb, url) in [(Method::PATCH, &path), (Method::DELETE, &record)] {
            call(&reader.visitor(), verb.clone(), url, S::UNAUTHORIZED).await;
            reader
                .request(verb.clone(), url, None, None, S::FORBIDDEN)
                .await;
            let reply = owner
                .request(
                    verb,
                    url,
                    Some(ORIGIN),
                    Some(&json!({"note":"x"})),
                    S::NOT_FOUND,
                )
                .await;
            assert_eq!(value(reply)["error_code"], "NOT_FOUND");
        }
        for note in [
            json!(" 🗒\n<&> "),
            json!("字".repeat(4096)),
            json!(""),
            json!("  "),
            Value::Null,
        ] {
            expected["note"] = note.clone();
            let reply = change_note(
                &reader,
                &path,
                json!({"note":note,"user_id":1,"folder_id":7,"id":1}),
                S::OK,
            )
            .await;
            if root == OLD {
                assert_eq!(reply, expected);
            } else {
                assert_eq!(reply, json!({"success":true,"data":expected}));
            }
            assert_eq!(reader.data(NEW).await["items"][0]["note"], note);
        }
        for bad in [
            json!(true),
            json!(0),
            json!({}),
            json!([]),
            json!("a\u{0}b"),
            json!("字".repeat(4097)),
        ] {
            let err =
                change_note(&reader, &path, json!({"note":bad}), S::UNPROCESSABLE_ENTITY).await;
            assert_eq!(err["errors"][0]["field"], "body.note");
            assert_eq!(
                err["error_code"],
                if root == OLD {
                    "VALIDATION_ERROR"
                } else {
                    "VALIDATION_FAILED"
                }
            );
        }
        call(
            &reader,
            Method::DELETE,
            &format!("{root}/x"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        change_note(
            &reader,
            &format!("{root}/post/bad/note"),
            json!({}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        change_note(
            &reader,
            &format!("{root}/post/2/note"),
            json!({"note":"x"}),
            S::NOT_FOUND,
        )
        .await;
        call(&reader, Method::DELETE, &format!("{root}/1"), S::NOT_FOUND).await;
    }
    change_note(&reader, NOTE, json!({"note":"preserve"}), S::OK).await;
    for bad in [json!({}), json!([]), Value::Null] {
        change_note(
            &reader,
            "/api/v1/favorites/post/1/note",
            bad,
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert_eq!(reader.data(NEW).await["items"][0]["note"], "preserve");
    assert_eq!(change_note(&reader, NOTE, json!({}), S::OK).await, expected);
    change_note(&reader, NOTE, json!({"note":"clear"}), S::OK).await;
    assert_eq!(call(&reader, Method::PATCH, NOTE, S::OK).await, expected);
    db.withdraw("2", "base", None).await?;
    assert_eq!(reader.data(NEW).await["total"], 0);
    expected["note"] = json!("withdrawn");
    assert_eq!(
        change_note(&reader, NOTE, json!({"note":"withdrawn"}), S::OK).await,
        expected
    );
    assert_eq!(
        call(&reader, Method::DELETE, "/api/favorites/2", S::OK).await,
        json!({"success":true,"message":"已取消收藏"})
    );
    call(&reader, Method::DELETE, "/api/favorites/2", S::NOT_FOUND).await;
    assert_eq!(owner.data(NEW).await["total"], 1);
    assert_eq!(
        call(&owner, Method::DELETE, "/api/v1/favorites/1", S::OK).await,
        json!({"success":true,"data":{"is_favorited":false}})
    );
    Ok(())
}

fn edit_fields(html: &str) -> [(&'static str, &str); 4] {
    let field = |name: &str| {
        html.split_once(&format!("name=\"{name}\" value=\""))
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
    };
    [
        ("favorite_id", field("favorite_id")),
        ("confirm", field("confirm")),
        ("page", "2"),
        ("action", "note"),
    ]
}

#[tokio::test]
async fn list_forms_guard_the_reader_record_edition_and_previous_note() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("a", "Public", "Post").await?;
    let path = "/en/account/favorites";
    let initial = "</textarea><test> & <b>";
    send(&owner, OLD, json!({"post_id":1,"note":initial}), S::OK).await;
    let html = owner.get(path, S::OK).await;
    assert!(html.contains("Edit note") && html.contains(EDIT) && !html.contains("<test>"));
    let mut fields = edit_fields(&html).to_vec();
    owner.submit(EDIT, &fields, S::UNPROCESSABLE_ENTITY).await;
    let long = "🗒".repeat(4097);
    fields.push(("note", &long));
    owner.submit(EDIT, &fields, S::UNPROCESSABLE_ENTITY).await;
    fields.pop();
    fields.push(("note", "  edit\r\n秋日  "));
    reader.submit(EDIT, &fields, S::CONFLICT).await;
    let response = owner.submit(EDIT, &fields, S::SEE_OTHER).await;
    assert_eq!(
        response.headers[header::LOCATION],
        "/en/account/favorites?page=2"
    );
    assert_eq!(owner.data(NEW).await["items"][0]["note"], "edit\n秋日");
    owner.submit(EDIT, &fields, S::CONFLICT).await;
    fields.pop();
    fields[3] = ("action", "remove");
    owner.submit(EDIT, &fields, S::CONFLICT).await;
    let html = owner.get(path, S::OK).await;
    let mut fields = edit_fields(&html).to_vec();
    fields.push(("note", "  \t\r\n  "));
    owner.submit(EDIT, &fields, S::SEE_OTHER).await;
    assert!(owner.data(NEW).await["items"][0]["note"].is_null());
    let html = owner.get(path, S::OK).await;
    let mut fields = edit_fields(&html).to_vec();
    fields.push(("note", "stale"));
    let trash = db.trash_post("a", None).await?.unwrap();
    change_note(&owner, NOTE, json!({"note":"recycled"}), S::NOT_FOUND).await;
    owner.submit(EDIT, &fields, S::CONFLICT).await;
    db.publish("a", "Replacement", "Text").await?;
    send(&owner, OLD, json!({"post_id":1}), S::OK).await;
    owner.submit(EDIT, &fields, S::CONFLICT).await;
    let replacement = db.trash_post("a", None).await?.unwrap();
    db.purge_trash(replacement).await?;
    db.restore_trash(trash).await?.unwrap();
    owner.submit(EDIT, &fields, S::CONFLICT).await;
    let html = owner.get(path, S::OK).await;
    let mut fields = edit_fields(&html);
    fields[3] = ("action", "remove");
    call(&owner, Method::DELETE, REMOVE, S::OK).await;
    send(&owner, OLD, json!({"post_id":1}), S::OK).await;
    owner.submit(EDIT, &fields, S::CONFLICT).await;
    let html = owner.get(path, S::OK).await;
    let mut fields = edit_fields(&html);
    fields[3] = ("action", "remove");
    owner.submit(EDIT, &fields, S::SEE_OTHER).await;
    assert_eq!(owner.data(NEW).await["total"], 0);
    Ok(())
}

async fn send(c: &Client, path: &str, data: Value, expected: S) -> Value {
    let reply = c.post(path, &data, expected).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    value(reply)
}

#[tokio::test]
async fn only_the_current_reader_can_check_create_or_erase_a_favorite() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "subscriber", "subscriber").await;
    db.publish("hot", "Title", "hidden body").await?;
    db.publish("1", "Numeric slug", "Other").await?;
    for (verb, path) in [
        (Method::POST, OLD),
        (Method::DELETE, REMOVE),
        (Method::POST, CHECK),
    ] {
        call(&owner.visitor(), verb.clone(), path, S::UNAUTHORIZED).await;
        owner.request(verb, path, None, None, S::FORBIDDEN).await;
    }
    call(&owner.visitor(), Method::GET, OLD, S::UNAUTHORIZED).await;
    let blank = json!({"items":[],"total":0,"total_pages":0,"page":1,"page_size":20});
    assert_eq!(call(&reader, Method::GET, OLD, S::OK).await, blank);
    assert_eq!(
        send(&reader, CHECK, json!({"post_ids":[]}), S::OK).await,
        json!({"favorites":{}})
    );
    assert_eq!(
        send(
            &reader,
            OLD,
            json!({"post_id":"01","user_id":1,"folder_id":null,"note":"<b>private</b>"}),
            S::OK
        )
        .await,
        json!({"success":true,"message":"收藏成功"})
    );
    let duplicate = send(
        &reader,
        OLD,
        json!({"post_id":1,"folder_id":33}),
        S::BAD_REQUEST,
    )
    .await;
    assert_eq!(duplicate["error_code"], "BAD_REQUEST");
    assert_eq!(owner.data(NEW).await, blank);
    call(&owner, Method::DELETE, REMOVE, S::NOT_FOUND).await;
    let page = call(&reader, Method::GET, "/api/favorites?user_id=1", S::OK).await;
    assert_eq!(page, reader.data(NEW).await);
    assert_eq!(page["total"], 1);
    let row = &page["items"][0];
    assert_eq!(row["note"], "<b>private</b>");
    assert!(row["folder_id"].is_null());
    assert_eq!(row["post"]["slug"], "hot");
    assert_eq!(row["post"]["id"], 1);
    for key in [
        "hidden body",
        "user_id",
        "generation",
        "password_hash",
        "author",
        "trash_id",
    ] {
        assert!(!page.to_string().contains(key));
    }
    let record = row["id"].as_i64().unwrap();
    let batch = json!({"post_ids":[1,"01","02",0,-1,99,1],"user_id":1});
    let result = send(&reader, CHECK, batch.clone(), S::OK).await;
    assert_eq!(result["favorites"].as_object().unwrap().len(), 5);
    assert_eq!(
        result["favorites"]["1"],
        json!({"is_favorited":true,"favorite_id":record})
    );
    let no = json!({"is_favorited":false,"favorite_id":null});
    for key in ["2", "99", "0", "-1"] {
        assert_eq!(result["favorites"][key], no);
    }
    assert_eq!(
        send(&reader, "/api/v1/favorites/check", batch.clone(), S::OK).await["data"],
        result
    );
    assert_eq!(
        send(&owner, CHECK, batch.clone(), S::OK).await["favorites"]["1"],
        no
    );
    assert_eq!(
        send(&owner, NEW, json!({"post_id":1}), S::OK).await["data"]["is_favorited"],
        true
    );
    assert_ne!(owner.data(NEW).await["items"][0]["id"], record);
    assert_eq!(
        call(&reader, Method::DELETE, "/api/favorites/post/001.0", S::OK).await,
        json!({"success":true,"message":"已取消收藏"})
    );
    call(&reader, Method::DELETE, REMOVE, S::NOT_FOUND).await;
    assert_eq!(
        send(&reader, CHECK, batch, S::OK).await["favorites"]["1"],
        no
    );
    assert_eq!(owner.data(NEW).await["total"], 1);
    assert_eq!(
        call(&owner, Method::DELETE, "/api/v1/favorites/post/1", S::OK).await["data"]["is_favorited"],
        false
    );
    patch(&owner, 2, json!({"version":1,"is_banned":true}), S::OK).await;
    call(&reader, Method::GET, NEW, S::UNAUTHORIZED).await;
    send(&reader, CHECK, json!({"post_ids":[1]}), S::UNAUTHORIZED).await;
    Ok(())
}

#[tokio::test]
async fn validation_and_stable_paging_use_saved_time_and_the_visible_subset() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("favorites.db").display());
    let db = Database::connect(&url).await?;
    let c = Client::install_on(db.clone()).await;
    for slug in ["a", "b", "c"] {
        db.publish(slug, slug, "Text").await?;
    }
    for (path, data, field) in [
        (OLD, json!({}), "body.post_id"),
        (OLD, json!({"post_id":1.2}), "body.post_id"),
        (OLD, json!({"post_id":1,"note":false}), "body.note"),
        (
            OLD,
            json!({"post_id":1,"note":"a".repeat(4097)}),
            "body.note",
        ),
        (
            OLD,
            json!({"post_id":1,"folder_id":"abc"}),
            "body.folder_id",
        ),
        (CHECK, json!({"post_ids":[1,"bad"]}), "body.post_ids.1"),
        (CHECK, json!({"post_ids":vec![1;1001]}), "body.post_ids"),
        (CHECK, json!({"post_ids":1}), "body.post_ids"),
    ] {
        let err = send(&c, path, data, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(err["error_code"], "VALIDATION_ERROR");
        assert_eq!(err["errors"][0]["field"], field);
    }
    call(
        &c,
        Method::DELETE,
        "/api/favorites/post/bad",
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    for path in ["?page=0&page_size=101", "?folder_id=bad", "?page=1.5"] {
        call(
            &c,
            Method::GET,
            &format!("{OLD}{path}"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    send(&c, OLD, json!({"post_id":4}), S::NOT_FOUND).await;
    send(&c, OLD, json!({"post_id":1,"folder_id":123}), S::NOT_FOUND).await;
    for id in [3, 1, 2] {
        send(&c, OLD, json!({"post_id":id}), S::OK).await;
    }
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE favorites SET created_at='2026-02-01T00:00:00.000000000Z'")
        .execute(&pool)
        .await?;
    assert_eq!(c.data(NEW).await["items"][0]["post"]["id"], 2);
    assert_eq!(c.data("/api/v1/favorites?folder_id=1").await["total"], 0);
    db.withdraw("a", "base", None).await?;
    let page = c.data("/api/v1/favorites?page=0&page=2&page_size=1").await;
    assert_eq!(page["items"][0]["post"]["id"], 3);
    assert_eq!(page["total_pages"], 2);
    let last = c
        .data("/api/v1/favorites?page=9223372036854775807&page_size=100")
        .await;
    assert_eq!(last["items"], json!([]));
    assert_eq!(last["total"], 2);
    assert_eq!(
        send(&c, CHECK, json!({"post_ids":[1]}), S::OK).await["favorites"]["1"]["is_favorited"],
        true
    );
    send(&c, OLD, json!({"post_id":1}), S::NOT_FOUND).await;
    call(&c, Method::DELETE, REMOVE, S::OK).await;
    Ok(())
}

#[tokio::test]
async fn private_controls_follow_the_reader_and_edition_without_affecting_likes()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let (other, _) = add(&c, "reader", "subscriber").await;
    db.publish("hot", "<em>Title</em>", "article").await?;
    send(&c, OLD, json!({"post_id":1,"note":"<b>secret</b>"}), S::OK).await;
    for (prefix, title) in [
        ("", "我的收藏"),
        ("/en", "My favorites"),
        ("/ja", "お気に入り"),
        ("/zh_Hant", "我的收藏"),
    ] {
        let path = format!("{prefix}/account/favorites");
        let article = format!("{prefix}/posts/slug/hot");
        c.visitor().get(&path, S::SEE_OTHER).await;
        assert!(
            c.get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&path)
        );
        let list = c.get(&path, S::OK).await;
        for text in [
            title,
            "noindex, follow",
            "&lt;em&gt;Title&lt;/em&gt;",
            "&lt;b&gt;secret&lt;/b&gt;",
            &article,
        ] {
            assert!(list.contains(text), "{text}");
        }
        let html = c.get(&article, S::OK).await;
        assert!(html.contains("name=\"favorited\" value=\"false\""));
        assert!(html.contains("name=\"liked\" value=\"true\""));
        assert!(!html.contains("secret"));
        assert!(
            other
                .get(&article, S::OK)
                .await
                .contains("name=\"favorited\" value=\"true\"")
        );
        let guest = c.visitor().get(&article, S::OK).await;
        assert!(!guest.contains("data-favorite-form") && !guest.contains("aria-pressed"));
        let stamp = html
            .split_once("data-edition=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let fields = [
            ("slug", "hot"),
            ("favorited", "false"),
            ("confirm", stamp),
            ("page", "1"),
        ];
        other.submit(&path, &fields, S::CONFLICT).await;
        for _ in 0..2 {
            assert_eq!(
                c.submit(&path, &fields, S::SEE_OTHER).await.headers[header::LOCATION],
                path
            );
            assert_eq!(c.data(NEW).await["total"], 0);
        }
        let yes = [("slug", "hot"), ("favorited", "true"), ("confirm", stamp)];
        assert_eq!(
            c.submit(&path, &yes, S::SEE_OTHER).await.headers[header::LOCATION],
            article
        );
        send(&c, OLD, json!({"post_id":1}), S::BAD_REQUEST).await;
        call(&c, Method::DELETE, REMOVE, S::OK).await;
        send(&c, OLD, json!({"post_id":1,"note":"<b>secret</b>"}), S::OK).await;
    }
    let html = c.get("/posts/slug/hot", S::OK).await;
    let stamp = html
        .split_once("data-edition=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    db.trash_post("hot", None).await?;
    db.publish("hot", "Replacement", "Text").await?;
    c.submit(
        "/account/favorites",
        &[("slug", "hot"), ("favorited", "true"), ("confirm", stamp)],
        S::CONFLICT,
    )
    .await;
    assert_eq!(c.data(NEW).await["total"], 0);
    Ok(())
}

#[tokio::test]
async fn unavailable_favorites_fail_privately_and_recover_without_leaking_into_public_pages()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("offline.db").display());
    let db = Database::connect(&url).await?;
    let c = Client::install_on(db.clone()).await;
    db.publish("post", "Note", "Text").await?;
    send(&c, OLD, json!({"post_id":1}), S::OK).await;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE favorites RENAME TO unavailable")
        .execute(&pool)
        .await?;
    for (path, code) in [(OLD, "INTERNAL_SERVER_ERROR"), (NEW, "SERVER_ERROR")] {
        let err = call(&c, Method::GET, path, S::INTERNAL_SERVER_ERROR).await;
        assert_eq!(err["error_code"], code);
        assert!(!err.to_string().contains("unavailable"));
    }
    send(&c, CHECK, json!({"post_ids":[1]}), S::INTERNAL_SERVER_ERROR).await;
    send(&c, OLD, json!({"post_id":1}), S::INTERNAL_SERVER_ERROR).await;
    call(&c, Method::DELETE, REMOVE, S::INTERNAL_SERVER_ERROR).await;
    for root in [OLD, NEW] {
        let code = if root == OLD {
            "INTERNAL_SERVER_ERROR"
        } else {
            "SERVER_ERROR"
        };
        let err = change_note(
            &c,
            &format!("{root}/post/1/note"),
            json!({"note":"private"}),
            S::INTERNAL_SERVER_ERROR,
        )
        .await;
        assert_eq!(err["error_code"], code);
        assert!(!err.to_string().contains("private"));
        assert_eq!(
            call(
                &c,
                Method::DELETE,
                &format!("{root}/1"),
                S::INTERNAL_SERVER_ERROR
            )
            .await["error_code"],
            code
        );
    }
    assert!(
        c.get("/account/favorites", S::INTERNAL_SERVER_ERROR)
            .await
            .contains("noindex")
    );
    c.visitor().get("/posts/post", S::OK).await;
    assert!(
        !c.data("/api/v1/posts/post")
            .await
            .to_string()
            .contains("favorited")
    );
    sqlx::query("ALTER TABLE unavailable RENAME TO favorites")
        .execute(&pool)
        .await?;
    assert_eq!(c.data(NEW).await["total"], 1);
    Ok(())
}

async fn put(c: &Client, path: &str, body: Value, expected: S) -> Value {
    let reply = c
        .request(Method::PUT, path, Some(ORIGIN), Some(&body), expected)
        .await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    value(reply)
}

#[tokio::test]
async fn folder_routes_are_private_even_for_public_flags_and_preserve_notes() -> anyhow::Result<()>
{
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (c, _) = add(&owner, "reader", "subscriber").await;
    db.publish("post", "Post", "Text").await?;
    db.publish("other", "Other", "Text").await?;
    send(&owner, OLD, json!({"post_id":2}), S::OK).await;
    for base in [OLD, NEW] {
        let folders = format!("{base}/folders");
        let target = format!("{base}/post/1/folder");
        call(&c.visitor(), Method::GET, &folders, S::UNAUTHORIZED).await;
        for (verb, suffix) in [
            (Method::POST, "/folders"),
            (Method::PUT, "/folders/1"),
            (Method::DELETE, "/folders/1"),
            (Method::PATCH, "/post/1/folder"),
            (Method::PUT, "/2"),
        ] {
            let url = format!("{base}{suffix}");
            call(&c.visitor(), verb.clone(), &url, S::UNAUTHORIZED).await;
            c.request(verb, &url, None, None, S::FORBIDDEN).await;
        }
        for name in [
            json!(""),
            json!("   "),
            json!("<>"),
            json!("字".repeat(101)),
            json!(null),
            json!(7),
        ] {
            assert_eq!(
                send(&c, &folders, json!({"name":name}), S::UNPROCESSABLE_ENTITY).await["errors"]
                    [0]["field"],
                "body.name"
            );
        }
        let name = "字".repeat(100);
        let created = send(
            &c,
            &folders,
            json!({"name":name,"user_id":1,"description":"memo","is_public":true}),
            S::OK,
        )
        .await;
        let brief = if base == OLD {
            assert_eq!(created["message"], "收藏夹创建成功");
            &created["folder"]
        } else {
            &created["data"]
        };
        let id = brief["id"].as_i64().unwrap();
        assert_eq!(
            *brief,
            json!({"id":id,"description":"memo","name":name,"is_public":true})
        );
        let item = format!("{folders}/{id}");
        let query = format!("{NEW}?folder_id={id}");
        put(&owner, &item, json!({"name":"no"}), S::NOT_FOUND).await;
        call(&owner, Method::DELETE, &item, S::NOT_FOUND).await;
        send(
            &owner,
            base,
            json!({"post_id":1,"folder_id":id}),
            S::NOT_FOUND,
        )
        .await;
        change_note(
            &owner,
            &format!("{base}/post/2/folder"),
            json!({"folder_id":id}),
            S::NOT_FOUND,
        )
        .await;
        assert_eq!(
            owner.data("/api/v1/favorites/folders").await,
            json!({"items":[],"total":0})
        );
        send(
            &c,
            base,
            json!({"post_id":1,"folder_id":id,"note":"keep"}),
            S::OK,
        )
        .await;
        let row = c.data(&query).await["items"][0].clone();
        assert_eq!(row["folder_id"], id);
        let by_id = format!("{base}/{}", row["id"]);
        assert_ne!(row["id"], 1);
        put(&owner, &by_id, json!({"note":"foreign"}), S::NOT_FOUND).await;
        put(
            &c,
            &by_id,
            json!({"note":"no","folder_id":-1}),
            S::NOT_FOUND,
        )
        .await;
        put(&c, &by_id, json!({"note":null,"folder_id":null}), S::OK).await;
        assert_eq!(c.data(&query).await["items"][0], row);
        put(&c, &by_id, json!({"note":"","folder_id":0}), S::OK).await;
        assert_eq!(c.data(&query).await["total_pages"], 0);
        assert_eq!(c.data(NEW).await["items"][0]["note"], "");
        put(&c, &by_id, json!({"note":"keep","folder_id":id}), S::OK).await;
        put(
            &c,
            &item,
            json!({"description":null,"is_public":false,"name":"A&B"}),
            S::OK,
        )
        .await;
        let folder = &c.data("/api/v1/favorites/folders").await["items"][0];
        assert_eq!(folder["count"], 1);
        assert_eq!(folder["description"], "memo");
        assert_eq!(folder["name"], "A&B");
        assert_eq!(folder["is_public"], false);
        let missing = if base == OLD {
            S::OK
        } else {
            S::UNPROCESSABLE_ENTITY
        };
        call(&c, Method::PATCH, &target, missing).await;
        assert_eq!(c.data(&query).await["total"], i64::from(base == NEW));
        let cleared = change_note(&c, &target, json!({"folder_id":null}), S::OK).await;
        assert!(cleared.get("data").unwrap_or(&cleared)["folder_id"].is_null());
        let moved = change_note(&c, &target, json!({"folder_id":id}), S::OK).await;
        assert_eq!(
            *moved.get("data").unwrap_or(&moved),
            json!({"id":row["id"],"user_id":2,"post_id":1,
            "folder_id":id,"created_at":row["created_at"],"note":"keep"})
        );
        assert_eq!(
            change_note(&c, NOTE, json!({"note":"keep"}), S::OK).await["folder_id"],
            id
        );
        call(&c, Method::DELETE, &item, S::OK).await;
        assert_eq!(c.data(&query).await["total"], 0);
        let mut expected = row;
        expected["folder_id"] = Value::Null;
        assert_eq!(c.data(NEW).await["items"][0], expected);
        call(&c, Method::DELETE, &item, S::NOT_FOUND).await;
        call(&c, Method::DELETE, REMOVE, S::OK).await;
    }
    Ok(())
}

#[tokio::test]
async fn folder_forms_reject_stale_moves_renames_and_changes_of_reader() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let (other, _) = add(&c, "other", "subscriber").await;
    db.publish("one", "One", "Post").await?;
    send(&c, OLD, json!({"post_id":1,"note":"keep"}), S::OK).await;
    let page = "/en/account/favorites";
    let manage = "/en/account/favorites/folders";
    fn stamp(html: &str) -> &str {
        html.split_once("name=\"folder_confirm\" value=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
    }
    let html = c.get(page, S::OK).await;
    let fields = [
        ("page", "1"),
        ("filter", "0"),
        ("id", "0"),
        ("action", "create"),
        ("name", "  A&B  "),
        ("folder_confirm", stamp(&html)),
    ];
    other.submit(manage, &fields, S::CONFLICT).await;
    c.submit(manage, &fields, S::SEE_OTHER).await;
    let html = c.get(page, S::OK).await;
    assert!(html.contains("A&amp;B"));
    let mut form = edit_fields(&html).to_vec();
    form[3] = ("action", "move");
    form.push(("folder_id", "1"));
    c.submit(EDIT, &form, S::SEE_OTHER).await;
    c.submit(EDIT, &form, S::CONFLICT).await;
    let filtered = "/en/account/favorites?folder=1";
    let html = c.get(filtered, S::OK).await;
    let mut fields = [
        ("page", "1"),
        ("filter", "1"),
        ("id", "1"),
        ("action", "rename"),
        ("name", "B"),
        (
            "folder_confirm",
            stamp(html.split_once("class=\"folder-change\"").unwrap().1),
        ),
    ];
    assert_eq!(
        c.submit(manage, &fields, S::SEE_OTHER).await.headers[header::LOCATION],
        filtered
    );
    fields[3] = ("action", "delete");
    c.submit(manage, &fields, S::CONFLICT).await;
    assert_eq!(c.data(NEW).await["items"][0]["folder_id"], 1);
    Ok(())
}
