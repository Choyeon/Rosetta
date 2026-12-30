use super::history::call;
use super::*;
use rosetta_database::{DraftInput, Review};

const MINE: &str = "/api/v1/users/me/comments";
const OLD: &str = "/api/blog/users/me/comments";
const STATS: &str = "/api/v1/users/me/stats";
const PREVIOUS: &str = "/api/blog/users/me/stats";
const LEGACY: &str = "/api/posts/1/comments";
const NEW: &str = "/api/v1/posts/1/comments";
const TREE: &str = "/api/blog/posts/1/comments";

#[tokio::test]
async fn blog_tree_uses_only_the_current_row_number_and_returns_an_array() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    db.publish("note", "First", "Body").await?;
    db.publish("1", "Other", "Body").await?;
    owner
        .post(NEW, &json!({"content":"Numeric slug"}), S::CREATED)
        .await;
    for raw in ["0", "-1", "1", "999", "9223372036854775807"] {
        let path = format!("/api/blog/posts/{raw}/comments");
        assert_eq!(call(&guest, Method::GET, &path, S::OK).await, json!([]));
    }
    for raw in ["note", "id", "1__2", "1.2", "%FF", "9223372036854775808"] {
        let path = format!("/api/blog/posts/{raw}/comments?lang=en");
        let e = call(&guest, Method::GET, &path, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(e["error_code"], "VALIDATION_ERROR");
        assert_eq!(e["errors"][0]["field"], "path.post_id");
        assert_eq!(e["errors"][0]["type"], "int_parsing");
    }
    let row = value(
        owner
            .post(LEGACY, &json!({"content":"By row"}), S::CREATED)
            .await,
    );
    let expected = json!([{
        "id":row["id"],"post_id":1,"parent_id":null,"author_name":row["author_name"],
        "content":"By row","status":"approved","is_pinned":false,
        "created_at":row["created_at"],"likes_count":0,"replies":[],"reply_total":0
    }]);
    for raw in ["1", "%2B01", "0_1", "1.00"] {
        let path = format!("/api/blog/posts/{raw}/comments?page=999&page_size=bad&lang=ja");
        assert_eq!(call(&guest, Method::GET, &path, S::OK).await, expected);
    }
    db.withdraw("note", "base", None).await?;
    for c in [&guest, &owner] {
        assert_eq!(call(c, Method::GET, TREE, S::OK).await, json!([]));
        c.get("/comments/note/all", S::NOT_FOUND).await;
        assert!(
            c.get("/comments/1/all", S::OK)
                .await
                .contains("Numeric slug")
        );
    }
    Ok(())
}

#[tokio::test]
async fn blog_tree_and_reading_page_stay_public_after_review_changes() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Title", "Body").await?;
    owner
        .post(LEGACY, &json!({"content":"Root text"}), S::CREATED)
        .await;
    reader
        .post(
            LEGACY,
            &json!({"parent_id":1,"content":"<b>Answer</b>"}),
            S::CREATED,
        )
        .await;
    call(&guest, Method::POST, "/api/comments/2/like", S::OK).await;
    let q = format!("{TREE}?include_unapproved=true&page=0&page_size=1");
    let tree = call(&guest, Method::GET, &q, S::OK).await;
    assert_eq!(tree[0]["reply_total"], 1);
    let child = &tree[0]["replies"][0];
    assert_eq!(child["author_name"], "reader");
    assert_eq!(child["likes_count"], 1);
    assert_eq!(child["is_pinned"], false);
    assert_eq!(child["replies"], json!([]));
    assert_eq!(child.as_object().unwrap().len(), 11);
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/comments/note");
        let link = format!("{path}/all");
        assert!(
            guest
                .get(&path, S::OK)
                .await
                .contains(&format!("href=\"{link}\""))
        );
        let html = guest.get(&link, S::OK).await;
        assert!(html.contains("noindex, follow") && html.contains("Root text"));
        assert!(html.contains("&lt;b&gt;Answer") && !html.contains("<b>Answer"));
        assert!(html.contains(&format!("href=\"{path}?thread=1\"")));
    }
    assert!(!guest.get("/posts/note", S::OK).await.contains("Root text"));
    call(&owner, Method::POST, "/api/admin/comments/1/reject", S::OK).await;
    for c in [&owner, &reader, &guest] {
        assert_eq!(call(c, Method::GET, &q, S::OK).await, json!([]));
        let html = c.get("/en/comments/note/all", S::OK).await;
        assert!(html.contains("No public comments yet."));
        assert!(!html.contains("Root text") && !html.contains("Answer"));
    }
    assert_eq!(guest.data("/api/v1/comments/1/replies").await["total"], 1);
    Ok(())
}

#[tokio::test]
async fn comment_authority_publication_and_numeric_addresses() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let visitor = c.visitor();
    let (reader, _) = add(&c, "reader", "subscriber").await;
    db.publish("hot", "First", "Text").await?;
    db.publish("1", "Second", "Text").await?;
    let input = json!({"content":"  <em>hello</em> & 秋  ","parent_id":null});
    for path in [NEW, LEGACY] {
        visitor.post(path, &input, S::UNPROCESSABLE_ENTITY).await;
        reader
            .request(Method::POST, path, None, Some(&input), S::FORBIDDEN)
            .await;
        for body in [
            json!({"content":" \n  "}),
            json!({"content":" a "}),
            json!({"content":"界".repeat(3001)}),
            json!({"parent_id":0,"content":"ok"}),
            json!({"status":"approved","content":"ok"}),
            json!({"author_name":"someone","content":"ok"}),
            json!({"user_id":1,"content":"ok"}),
        ] {
            let bad = value(reader.post(path, &body, S::UNPROCESSABLE_ENTITY).await);
            assert_eq!(
                bad["error_code"],
                if path == NEW {
                    "VALIDATION_FAILED"
                } else {
                    "VALIDATION_ERROR"
                }
            );
        }
    }
    let row = value(reader.post(LEGACY, &input, S::CREATED).await);
    assert_eq!(row["post_id"], 1);
    assert_eq!(row["user_id"], 2);
    assert_eq!(row["author_name"], "reader");
    assert_eq!(row["content"], "<em>hello</em> & 秋");
    assert_eq!(row["status"], "approved");
    let v1 = value(
        reader
            .post(NEW, &json!({"content":"字".repeat(3000)}), S::CREATED)
            .await,
    );
    assert_eq!(v1["data"]["post_id"], 2);
    let duplicate = reader
        .post("/api/posts/hot/comments", &input, S::TOO_MANY_REQUESTS)
        .await;
    assert_eq!(duplicate.headers[header::RETRY_AFTER], "30");
    assert_eq!(value(duplicate)["error_code"], "TOO_FREQUENT_COMMENT");
    let public = call(&visitor, Method::GET, LEGACY, S::OK).await;
    assert_eq!(public["items"][0]["content"], row["content"]);
    let root = &public["items"][0];
    assert_eq!(root.as_object().unwrap().len(), 10);
    assert_eq!(root["parent_id"], Value::Null);
    assert_eq!(root["reply_total"], 0);
    assert_eq!(root["replies"], json!([]));
    let html = visitor.get("/en/comments/hot", S::OK).await;
    assert!(html.contains("&lt;em&gt;hello") && !html.contains("<em>hello"));
    assert!(
        !visitor
            .get("/posts/slug/hot", S::OK)
            .await
            .contains("name=\"content\"")
    );
    for path in [OLD, MINE, STATS, PREVIOUS] {
        call(&visitor, Method::GET, path, S::UNAUTHORIZED).await;
    }
    for path in [MINE, OLD] {
        let url = format!("{path}?page=0&page_size=101");
        call(&visitor, Method::GET, &url, S::UNAUTHORIZED).await;
        let bad = call(&reader, Method::GET, &url, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(bad["errors"][0]["field"], "query.page");
        assert_eq!(bad["errors"][1]["field"], "query.page_size");
    }
    let data = call(
        &reader,
        Method::GET,
        &format!("{OLD}?user_id=1&page=0&page=1&page_size=1"),
        S::OK,
    )
    .await;
    assert_eq!(data, reader.data(&format!("{MINE}?page_size=1")).await);
    assert_eq!(data["items"][0].as_object().unwrap().len(), 8);
    assert_eq!(data["items"][0]["post_title"], "Second");
    assert_eq!(data["total_pages"], 2);
    assert_eq!(c.data(&format!("{MINE}?user_id=2")).await["total"], 0);
    assert_eq!(
        reader.data(&format!("{MINE}?page=3&page_size=1")).await,
        json!({"total":2,"total_pages":2,"items":[],"page":3,"page_size":1})
    );
    db.withdraw("hot", "base", None).await?;
    for path in [LEGACY, "/api/v1/posts/hot/comments"] {
        let missing = value(c.post(path, &input, S::NOT_FOUND).await);
        assert_eq!(
            missing["error_code"],
            if path == LEGACY {
                "POST_NOT_FOUND"
            } else {
                "NOT_FOUND"
            }
        );
        visitor.get(path, S::NOT_FOUND).await;
    }
    visitor.get("/comments/hot", S::NOT_FOUND).await;
    let list = reader.data(MINE).await;
    assert!(list["items"][1]["post_title"].is_null() && list["items"][1]["post_slug"].is_null());
    assert_eq!(list["items"][1]["content"], row["content"]);
    Ok(())
}

#[tokio::test]
async fn review_visibility_and_received_likes_match_account_totals() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_router(
        rosetta::app_with_review(db.clone(), ORIGIN, Review::Required).await?,
    )
    .await;
    let (reader, _) = add(&c, "reader", "subscriber").await;
    db.publish("first", "Title", "Article").await?;
    db.publish("second", "Other", "Body").await?;
    db.publish_as(2, "other", "Reader", "Body", None, None)
        .await?;
    for (actor, slug) in [
        (&reader, "first"),
        (&c, "first"),
        (&reader, "second"),
        (&c, "other"),
    ] {
        call(
            actor,
            Method::POST,
            &format!("/api/v1/posts/{slug}/like"),
            S::OK,
        )
        .await;
    }
    for (actor, slug, count) in [(&reader, "other", 1), (&c, "other", 2), (&c, "first", 1)] {
        let path = format!("/api/posts/{slug}/comments");
        let row = value(
            actor
                .post(&path, &json!({"content":"Pending text"}), S::CREATED)
                .await,
        );
        assert_eq!(row["status"], "pending");
        for (client, visible) in [
            (&c, true),
            (&reader, slug == "other"),
            (&c.visitor(), false),
        ] {
            let list = call(
                client,
                Method::GET,
                &format!("{path}?include_unapproved=true"),
                S::OK,
            )
            .await;
            assert_eq!(list["total"], if visible { count } else { 0 });
            assert_eq!(call(client, Method::GET, &path, S::OK).await["total"], 0);
            assert!(
                !client
                    .get(&format!("/comments/{slug}"), S::OK)
                    .await
                    .contains("Pending text")
            );
        }
    }
    db.withdraw("second", "base", None).await?;
    let stats = json!({"posts":2,"comments":2,"likes":3});
    assert_eq!(c.data(STATS).await, stats);
    assert_eq!(c.data(PREVIOUS).await, stats);
    assert_eq!(
        reader.data(STATS).await,
        json!({"posts":1,"comments":1,"likes":1})
    );
    assert_eq!(c.data(MINE).await["items"][0]["active"], false);
    db.save_draft(
        DraftInput {
            slug: "draft",
            title: "Private",
            body: "Unlisted",
            category: None,
            tags: &[],
            base_version: None,
        },
        None,
    )
    .await?;
    assert_eq!(c.data(STATS).await["posts"], 3);
    c.post(
        "/api/posts/draft/comments",
        &json!({"content":"No draft"}),
        S::NOT_FOUND,
    )
    .await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let page = format!("{prefix}/account/comments");
        let body = c.get(&format!("{prefix}/account"), S::OK).await;
        assert!(body.contains("account-stats") && body.contains(&page));
        let mine = c.get(&page, S::OK).await;
        assert!(mine.contains("Pending text") && mine.contains("noindex, follow"));
        assert!(
            c.get(&format!("{prefix}/posts/first"), S::OK)
                .await
                .contains(&page)
        );
        c.visitor().get(&page, S::SEE_OTHER).await;
        c.get(&format!("{page}?page=0"), S::NOT_FOUND).await;
        c.get(&format!("{page}?page=2"), S::SEE_OTHER).await;
    }
    Ok(())
}

#[tokio::test]
async fn comment_byline_respects_current_privacy_without_hiding_text() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("topic", "Test", "Article").await?;
    reader
        .post(LEGACY, &json!({"content":"A public response"}), S::CREATED)
        .await;
    let guest = owner.visitor();
    let url = "/api/v1/posts/topic/comments";
    assert_eq!(guest.data(url).await["items"][0]["author_name"], "reader");
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let html = reader
            .get(&format!("{prefix}/account/settings"), S::OK)
            .await;
        assert!(html.contains("name=\"show_comments\""));
    }
    let path = "/en/account/preferences";
    reader
        .submit(
            path,
            &[("version", "0"), ("public_profile", "true")],
            S::SEE_OTHER,
        )
        .await;
    let hidden = guest.data(url).await;
    assert_eq!(hidden["items"][0]["author_name"], "");
    assert_eq!(hidden["items"][0]["content"], "A public response");
    let display = guest.get("/en/comments/topic", S::OK).await;
    assert!(display.contains("Reader") && !display.contains(">reader<"));
    reader
        .submit(
            path,
            &[
                ("version", "1"),
                ("public_profile", "true"),
                ("show_comments", "true"),
            ],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(guest.data(url).await["items"][0]["author_name"], "reader");
    reader
        .submit(
            path,
            &[("version", "2"), ("show_comments", "true")],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(guest.data(url).await["items"][0]["author_name"], "");
    Ok(())
}

const DELETE: &str = "/api/comments";
const DELETE_V1: &str = "/api/v1/comments";

#[tokio::test]
async fn own_delete_never_inherits_moderation_permissions() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    let (staff, _) = add(&owner, "staff", "admin").await;
    db.publish("topic", "Test", "Article").await?;
    reader
        .post(LEGACY, &json!({"content":"Private control"}), S::CREATED)
        .await;
    for prefix in [DELETE, DELETE_V1] {
        let path = format!("{prefix}/1");
        call(&owner.visitor(), Method::DELETE, &path, S::UNAUTHORIZED).await;
        reader
            .request(Method::DELETE, &path, None, None, S::FORBIDDEN)
            .await;
        let missing = call(
            &reader,
            Method::DELETE,
            &format!("{prefix}/999"),
            S::NOT_FOUND,
        )
        .await;
        assert_eq!(missing["error_code"], "COMMENT_NOT_FOUND");
        for other in [&owner, &staff] {
            assert_eq!(
                call(other, Method::DELETE, &path, S::NOT_FOUND).await,
                missing
            );
            assert_eq!(
                value(
                    other
                        .request(
                            Method::DELETE,
                            &path,
                            Some(ORIGIN),
                            Some(&json!({"version":9})),
                            S::NOT_FOUND
                        )
                        .await
                ),
                missing
            );
        }
        for body in [
            json!({"user_id":2}),
            json!({"version":null}),
            json!({"version":0}),
            json!([1]),
        ] {
            let bad = value(
                reader
                    .request(
                        Method::DELETE,
                        &path,
                        Some(ORIGIN),
                        Some(&body),
                        S::UNPROCESSABLE_ENTITY,
                    )
                    .await,
            );
            assert_eq!(
                bad["error_code"],
                if prefix == DELETE {
                    "VALIDATION_ERROR"
                } else {
                    "VALIDATION_FAILED"
                }
            );
        }
        call(
            &reader,
            Method::DELETE,
            &format!("{path}?user_id=1"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(db.trash_count().await?, 0);
        let success = call(&reader, Method::DELETE, &path, S::OK).await;
        if prefix == DELETE {
            assert_eq!(
                success,
                json!({"success":true,"message":"评论已移入回收站"})
            );
        } else {
            assert_eq!(success, json!({"success":true,"data":{"id":1}}));
        }
        assert_eq!(
            call(&reader, Method::DELETE, &path, S::NOT_FOUND).await,
            missing
        );
        assert_eq!(reader.data(STATS).await["comments"], 0);
        assert_eq!(reader.data(MINE).await["total"], 0);
        assert_eq!(call(&reader, Method::GET, LEGACY, S::OK).await["total"], 0);
        let bin = db.trash(1, 0).await?.remove(0);
        let restore = format!("/api/v1/trash/{}/restore", bin.id);
        call(&reader, Method::POST, &restore, S::FORBIDDEN).await;
        call(&staff, Method::POST, &restore, S::OK).await;
        assert_eq!(reader.data(STATS).await["comments"], 1);
    }
    Ok(())
}

#[tokio::test]
async fn private_controls_follow_the_account_even_with_hidden_byline() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Title", "Text").await?;
    reader
        .post(LEGACY, &json!({"content":"Delete this"}), S::CREATED)
        .await;
    reader
        .submit(
            "/account/preferences",
            &[("version", "0"), ("public_profile", "true")],
            S::SEE_OTHER,
        )
        .await;
    let guest = owner.visitor();
    let public = call(&guest, Method::GET, LEGACY, S::OK).await;
    assert_eq!(public["items"][0]["author_name"], "");
    let root = &public["items"][0];
    assert_eq!(root.as_object().unwrap().len(), 10);
    assert_eq!(root["parent_id"], Value::Null);
    assert_eq!(root["reply_total"], 0);
    assert_eq!(root["replies"], json!([]));
    assert_eq!(public, call(&reader, Method::GET, LEGACY, S::OK).await);
    assert!(reader.data(MINE).await["items"][0].get("version").is_none());
    for (prefix, label) in [
        ("", "删除我的评论"),
        ("/en", "Delete my comment"),
        ("/ja", "自分のコメントを削除"),
        ("/zh_Hant", "刪除我的評論"),
    ] {
        let url = format!("{prefix}/comments/note");
        for client in [&guest, &owner] {
            let html = client.get(&url, S::OK).await;
            assert!(!html.contains("own-comment") && !html.contains(">reader<"));
        }
        for path in [url, format!("{prefix}/account/comments")] {
            let html = reader.get(&path, S::OK).await;
            assert!(html.contains(&format!("action=\"{prefix}/account/comments/delete\"")));
            assert!(html.contains(label) && html.contains("name=\"version\" value=\"1\""));
        }
    }
    let path = "/en/account/comments/delete";
    let form = [
        ("id", "1"),
        ("version", "1"),
        ("page", "1"),
        ("confirm", "delete"),
        ("slug", "note"),
    ];
    owner.submit(path, &form, S::NOT_FOUND).await;
    reader
        .submit(path, &form[..3], S::UNPROCESSABLE_ENTITY)
        .await;
    let mut invalid = form;
    invalid[4] = ("slug", "//invalid");
    reader.submit(path, &invalid, S::UNPROCESSABLE_ENTITY).await;
    let reply = reader.submit(path, &form, S::SEE_OTHER).await;
    assert_eq!(
        reply.headers[header::LOCATION],
        "/en/comments/note?removed=1"
    );
    let html = reader.get("/en/comments/note?removed=1", S::OK).await;
    assert!(html.contains("Comment moved to the trash.") && !html.contains("Delete this"));
    reader.submit(path, &form, S::NOT_FOUND).await;
    db.restore_trash(db.trash(1, 0).await?[0].id)
        .await?
        .unwrap();
    reader.submit(path, &form, S::CONFLICT).await;
    let back = call(&guest, Method::GET, LEGACY, S::OK).await;
    assert_eq!(back, public);
    Ok(())
}

#[tokio::test]
async fn private_list_deletes_unpublished_text_but_not_recycled_rows() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_router(
        rosetta::app_with_review(db.clone(), ORIGIN, Review::Required).await?,
    )
    .await;
    db.publish("note", "Secret heading", "Text").await?;
    owner
        .post(LEGACY, &json!({"content":"Pending reply"}), S::CREATED)
        .await;
    assert!(db.withdraw("note", "base", None).await?);
    let html = owner.get("/account/comments", S::OK).await;
    assert!(
        html.contains("Pending reply")
            && !html.contains("Secret heading")
            && !html.contains("/comments/note")
    );
    let bin = db
        .trash_post("note", db.draft_version("note").await?)
        .await?
        .unwrap();
    let input = json!({"version":1});
    let url = "/api/v1/comments/1";
    for (status, code) in [
        (S::NOT_FOUND, "COMMENT_NOT_FOUND"),
        (S::CONFLICT, "COMMENT_CHANGED"),
    ] {
        if status == S::CONFLICT {
            db.restore_trash(bin).await?.unwrap();
        }
        let e = value(
            owner
                .request(Method::DELETE, url, Some(ORIGIN), Some(&input), status)
                .await,
        );
        assert_eq!(e["error_code"], code);
    }
    let reply = owner
        .submit(
            "/ja/account/comments/delete",
            &[
                ("id", "1"),
                ("version", "2"),
                ("page", "2"),
                ("confirm", "delete"),
            ],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(
        reply.headers[header::LOCATION],
        "/ja/account/comments?removed=1&page=2"
    );
    let empty = owner
        .request(
            Method::GET,
            "/ja/account/comments?removed=1&page=2",
            None,
            None,
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(
        empty.headers[header::LOCATION],
        "/ja/account/comments?removed=1"
    );
    assert_eq!(owner.data(STATS).await["comments"], 0);
    Ok(())
}

#[tokio::test]
async fn replies_require_a_root_on_the_selected_publication() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "First", "Body").await?;
    db.publish("1", "Second", "Body").await?;
    let root = value(
        owner
            .post(LEGACY, &json!({"content":"First root"}), S::CREATED)
            .await,
    );
    let reply = json!({"parent_id":root["id"],"content":"A reply"});
    assert_eq!(
        value(reader.post(NEW, &reply, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "COMMENT_PARENT_WRONG_POST"
    );
    let row = value(
        reader
            .post("/api/v1/posts/note/comments", &reply, S::CREATED)
            .await,
    );
    assert_eq!(row["data"]["parent_id"], 1);
    for path in [LEGACY, "/api/v1/posts/note/comments"] {
        for (id, status, code) in [
            (999, S::NOT_FOUND, "COMMENT_PARENT_NOT_FOUND"),
            (2, S::UNPROCESSABLE_ENTITY, "NESTED_REPLY_TOO_DEEP"),
        ] {
            let err = value(
                reader
                    .post(
                        path,
                        &json!({"content":"Invalid target","parent_id":id}),
                        status,
                    )
                    .await,
            );
            assert_eq!(err["error_code"], code);
        }
        owner.post(path, &reply, S::TOO_MANY_REQUESTS).await;
        owner
            .visitor()
            .post(path, &reply, S::UNPROCESSABLE_ENTITY)
            .await;
    }
    let entries = owner.data("/api/v1/admin/comments").await;
    assert_eq!(entries["items"][0]["parent_ref"]["id"], 1);
    assert_eq!(entries["items"][1]["reply_total"], 1);
    let guest = owner.visitor();
    for prefix in [DELETE, DELETE_V1] {
        for id in [2, 999] {
            let path = format!("{prefix}/{id}/replies");
            let result = call(&guest, Method::GET, &path, S::OK).await;
            let data = result.get("data").unwrap_or(&result);
            assert_eq!(data["total"], 0);
            assert_eq!(data["total_pages"], 0);
        }
        let path = format!("{prefix}/1/replies?page=0&page_size=101");
        let err = call(&guest, Method::GET, &path, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(err["errors"].as_array().unwrap().len(), 2);
        guest
            .get(&format!("{prefix}/oops/replies"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    db.withdraw("note", "base", None).await?;
    assert_eq!(guest.data("/api/v1/comments/1/replies").await["total"], 0);
    assert_eq!(
        value(reader.post(NEW, &reply, S::NOT_FOUND).await)["error_code"],
        "COMMENT_PARENT_NOT_FOUND"
    );
    guest.get("/comments/note?thread=1", S::NOT_FOUND).await;
    Ok(())
}

#[tokio::test]
async fn reply_visibility_follows_the_viewer_without_exposing_identifiers() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_router(
        rosetta::app_with_review(db.clone(), ORIGIN, Review::Required).await?,
    )
    .await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    let (other, _) = add(&owner, "other", "subscriber").await;
    let guest = owner.visitor();
    db.publish("note", "Title", "Body").await?;
    owner
        .post(LEGACY, &json!({"content":"Public root"}), S::CREATED)
        .await;
    call(
        &owner,
        Method::POST,
        "/api/v1/admin/comments/1/approve",
        S::OK,
    )
    .await;
    let reply = value(
        reader
            .post(
                LEGACY,
                &json!({"parent_id":1,"content":"Private reply"}),
                S::CREATED,
            )
            .await,
    );
    assert_eq!(reply["parent_id"], 1);
    assert_eq!(reply["status"], "pending");
    for (action, public, own) in [("reject", 0, 1), ("spam", 0, 0), ("approve", 1, 1)] {
        call(
            &owner,
            Method::POST,
            &format!("/api/admin/comments/2/{action}"),
            S::OK,
        )
        .await;
        for (who, expected) in [
            (&guest, public),
            (&other, public),
            (&reader, own),
            (&owner, 1),
        ] {
            let list = call(who, Method::GET, LEGACY, S::OK).await;
            assert_eq!(list["items"][0]["reply_total"], public);
            let private = who
                .data("/api/v1/posts/note/comments?include_unapproved=false&include_unapproved=YES")
                .await;
            let row = &private["items"][0];
            assert_eq!(row["reply_total"], expected);
            let legacy = call(who, Method::GET, "/api/comments/1/replies", S::OK).await;
            assert_eq!(legacy, who.data("/api/v1/comments/1/replies").await);
            assert_eq!(legacy["total"], expected);
            assert_eq!(legacy["items"], row["replies"]);
            if expected == 1 {
                let child = &legacy["items"][0];
                assert_eq!(child["content"], "Private reply");
                for key in [
                    "own_version",
                    "version",
                    "user_id",
                    "username",
                    "session_version",
                ] {
                    assert!(child.get(key).is_none());
                }
            }
        }
    }
    owner
        .get(
            "/api/posts/note/comments?include_unapproved=invalid",
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    reader
        .submit(
            "/account/preferences",
            &[("version", "0"), ("public_profile", "true")],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(
        guest.data("/api/v1/comments/1/replies").await["items"][0]["author_name"],
        ""
    );
    assert_eq!(
        guest.data("/api/v1/posts/note/comments").await["items"][0]["replies"][0]["author_name"],
        ""
    );
    Ok(())
}

#[tokio::test]
async fn thread_forms_are_localized_and_bound_to_the_reader_and_article() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Title", "Body").await?;
    owner
        .post(LEGACY, &json!({"content":"Root text"}), S::CREATED)
        .await;
    let html = reader.get("/comments/note", S::OK).await;
    let stamp = html
        .split_once("name=\"confirm\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let form = [
        ("slug", "note"),
        ("parent_id", "1"),
        ("content", "<em>quoted</em>"),
        ("confirm", stamp),
    ];
    owner.submit("/account/comments", &form, S::CONFLICT).await;
    reader
        .submit("/account/comments", &form, S::SEE_OTHER)
        .await;
    for (prefix, label) in [
        ("", "查看全部回复"),
        ("/en", "View all replies"),
        ("/ja", "返信をすべて見る"),
        ("/zh_Hant", "查看所有回覆"),
    ] {
        let path = format!("{prefix}/comments/note");
        let thread = format!("{path}?thread=1");
        let page = reader.get(&path, S::OK).await;
        assert!(page.contains(label) && page.contains(&thread));
        for url in [&path, &thread] {
            let guest = owner.visitor().get(url, S::OK).await;
            assert!(guest.contains("guest-comment") && !guest.contains("own-comment"));
            assert!(!guest.contains("reply-form"));
            let html = reader.get(url, S::OK).await;
            assert_eq!(html.matches("name=\"parent_id\"").count(), 1);
            assert_eq!(html.matches("class=\"own-comment\"").count(), 1);
            assert!(html.contains("&lt;em&gt;quoted") && !html.contains("<em>quoted"));
        }
        reader.get(&format!("{thread}&page=2"), S::SEE_OTHER).await;
        reader.get(&format!("{path}?thread=2"), S::NOT_FOUND).await;
    }
    let bin = db.trash_post("note", None).await?.unwrap();
    db.restore_trash(bin).await?.unwrap();
    reader.submit("/account/comments", &form, S::CONFLICT).await;
    Ok(())
}

const LIKE: &str = "/api/comments/1/like";
const V1_LIKE: &str = "/api/v1/comments/1/like";

#[tokio::test]
async fn comment_likes_repeat_without_touching_article_likes_or_versions() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Title", "Body").await?;
    let row = value(
        owner
            .post(LEGACY, &json!({"content":"Root"}), S::CREATED)
            .await,
    );
    assert_eq!(row["likes_count"], 0);
    reader
        .post(
            LEGACY,
            &json!({"parent_id":1,"content":"Child"}),
            S::CREATED,
        )
        .await;
    let article = guest.data("/api/v1/posts/note").await;
    let stats = owner.data(STATS).await;
    guest
        .request(Method::POST, LIKE, None, None, S::FORBIDDEN)
        .await;
    for n in 1..=2 {
        assert_eq!(
            call(&guest, Method::POST, LIKE, S::OK).await,
            json!({"success":true,"likes_count":n})
        );
    }
    assert_eq!(
        value(
            reader
                .post(V1_LIKE, &json!({"likes_count":100}), S::OK)
                .await
        ),
        json!({"success":true,"data":{"likes_count":3}})
    );
    call(&guest, Method::POST, "/api/comments/2/like", S::OK).await;
    let rows = guest.data("/api/v1/posts/note/comments").await;
    let root = &rows["items"][0];
    assert_eq!(root["likes_count"], 3);
    assert_eq!(root["replies"][0]["likes_count"], 1);
    assert_eq!(
        guest.data("/api/v1/comments/1/replies").await["items"][0]["likes_count"],
        1
    );
    assert_eq!(owner.data(MINE).await["items"][0]["likes_count"], 3);
    let queue = owner.data("/api/v1/admin/comments").await;
    let entry = queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == 1)
        .unwrap();
    assert_eq!(entry["version"], 1);
    assert_eq!(entry["likes_count"], 3);
    assert_eq!(article, guest.data("/api/v1/posts/note").await);
    assert_eq!(stats, owner.data(STATS).await);
    assert_eq!(reader.data("/api/v1/users/me/likes").await["total"], 0);
    for prefix in ["/api/comments", "/api/v1/comments"] {
        call(
            &guest,
            Method::POST,
            &format!("{prefix}/bad/like"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        let err = call(
            &guest,
            Method::POST,
            &format!("{prefix}/99/like"),
            S::NOT_FOUND,
        )
        .await;
        assert_eq!(err["error_code"], "COMMENT_NOT_FOUND");
    }
    db.withdraw("note", "base", None).await?;
    assert_eq!(
        call(&owner, Method::POST, V1_LIKE, S::NOT_FOUND).await["error_code"],
        "COMMENT_NOT_FOUND"
    );
    Ok(())
}

#[tokio::test]
async fn comment_like_window_includes_errors_forms_and_both_api_versions() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    db.publish("note", "Title", "Body").await?;
    owner
        .post(LEGACY, &json!({"content":"Root"}), S::CREATED)
        .await;
    let guest = owner.visitor();
    let form = [("id", "1"), ("page", "1")];
    owner
        .submit("/comments/note/like", &form, S::SEE_OTHER)
        .await;
    call(&guest, Method::POST, "/api/comments/12/like", S::NOT_FOUND).await;
    for _ in 0..28 {
        call(&guest, Method::POST, LIKE, S::OK).await;
    }
    let blocked = owner
        .request(
            Method::POST,
            V1_LIKE,
            Some(ORIGIN),
            None,
            S::TOO_MANY_REQUESTS,
        )
        .await;
    let delay = blocked.headers[header::RETRY_AFTER]
        .to_str()?
        .parse::<u64>()?;
    assert!((1..=60).contains(&delay));
    let err = value(blocked);
    assert_eq!(err["error_code"], "RATE_LIMIT_EXCEEDED");
    assert_eq!(err["retry_after"], delay);
    let response = owner
        .submit("/en/comments/note/like", &form, S::TOO_MANY_REQUESTS)
        .await;
    assert!(response.body.contains("Too many requests"));
    assert_eq!(
        guest.data("/api/v1/posts/note/comments").await["items"][0]["likes_count"],
        29
    );
    Ok(())
}

#[tokio::test]
async fn comment_like_forms_stay_on_the_same_article_and_reply_page() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Title", "Body").await?;
    db.publish("second", "Other", "Body").await?;
    owner
        .post(LEGACY, &json!({"content":"Root"}), S::CREATED)
        .await;
    reader
        .post(
            LEGACY,
            &json!({"parent_id":1,"content":"Child"}),
            S::CREATED,
        )
        .await;
    let form = [("id", "2"), ("page", "1"), ("thread", "1")];
    owner
        .submit("/comments/second/like", &form, S::NOT_FOUND)
        .await;
    owner
        .submit(
            "/comments/note/like",
            &[("id", "1"), ("page", "0")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    for (prefix, label) in [
        ("", "已赞"),
        ("/en", "Liked"),
        ("/ja", "いいねしました"),
        ("/zh_Hant", "已按讚"),
    ] {
        let url = format!("{prefix}/comments/note");
        let html = owner.visitor().get(&url, S::OK).await;
        assert_eq!(html.matches("class=\"comment-like\"").count(), 2);
        let response = reader
            .submit(&format!("{url}/like"), &form, S::SEE_OTHER)
            .await;
        let target = format!("{url}?liked=2&thread=1");
        assert_eq!(
            response.headers[header::LOCATION],
            format!("{target}#comment-2")
        );
        let page = owner.visitor().get(&target, S::OK).await;
        assert!(page.contains(label) && page.contains("disabled"));
    }
    assert_eq!(
        owner.data("/api/v1/comments/1/replies").await["items"][0]["likes_count"],
        4
    );
    Ok(())
}
