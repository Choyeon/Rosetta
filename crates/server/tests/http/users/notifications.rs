//! Exercise the production router with synthetic comments and in-memory accounts.
use super::history::call;
use super::*;
use rosetta_database::Review;

const LEGACY: &str = "/api/notifications";
const V1: &str = "/api/v1/notifications";
const PAGE: &str = "/account/notifications";
const POST: &str = "post_comment_received";
const REPLY: &str = "comment_reply_received";

async fn api(c: &Client, base: &str, method: Method, suffix: &str) -> Value {
    let mut result = call(c, method.clone(), &format!("{base}{suffix}"), S::OK).await;
    let data = if base == V1 {
        assert_eq!(result["success"], true);
        assert!(result["data"].is_object());
        result["data"].take()
    } else {
        assert!(result.get("data").is_none());
        result
    };
    if method != Method::GET {
        assert_eq!(data["success"], true);
        assert!(data["message"].as_str().is_some_and(|s| !s.is_empty()));
    }
    data
}

async fn comment(c: &Client, slug: &str, body: Value) -> i64 {
    let path = format!("/api/posts/{slug}/comments");
    value(c.post(&path, &body, S::CREATED).await)["id"]
        .as_i64()
        .unwrap()
}

async fn counts(c: &Client, total: u32, unread: u32) {
    let list = c.data(V1).await;
    assert_eq!(list["total"], total);
    assert_eq!(list["unread_count"], unread);
    let stats = c.data(&format!("{V1}/stats")).await;
    assert_eq!(stats["total"], total);
    assert_eq!(stats["unread"], unread);
    assert_eq!(stats["read"], total - unread);
    if total == 0 {
        assert_eq!(list["items"], json!([]));
        assert_eq!(list["total_pages"], 0);
        assert_eq!(stats["type_distribution"], json!({}));
    }
}

#[tokio::test]
async fn both_namespaces_require_login_origin_and_valid_parameters() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    for base in [LEGACY, V1] {
        for (method, suffix) in [
            (Method::GET, ""),
            (Method::GET, "/stats"),
            (Method::POST, "/1/read"),
            (Method::POST, "/read-all"),
            (Method::DELETE, "/1"),
            (Method::DELETE, ""),
        ] {
            let path = format!("{base}{suffix}");
            call(&guest, method.clone(), &path, S::UNAUTHORIZED).await;
            if method != Method::GET {
                owner.request(method, &path, None, None, S::FORBIDDEN).await;
            }
        }
        for (method, suffix) in [
            (Method::GET, "?page=0"),
            (Method::GET, "?page=bad"),
            (Method::GET, "?page_size=0"),
            (Method::GET, "?page_size=101"),
            (Method::GET, "?unread_only=maybe"),
            (Method::DELETE, "?read_only=maybe"),
            (Method::POST, "/bad/read"),
            (Method::DELETE, "/bad"),
        ] {
            let error = call(
                &owner,
                method,
                &format!("{base}{suffix}"),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
            let code = if base == LEGACY {
                "VALIDATION_ERROR"
            } else {
                "VALIDATION_FAILED"
            };
            assert_eq!(error["error_code"], code);
            assert!(error["errors"][0]["field"].is_string());
        }
        // A DELETE-only /{id} route can produce 405 for an unregistered GET.
        for suffix in ["/unread-count", "/ws"] {
            let request = Request::get(format!("{base}{suffix}"))
                .header(header::HOST, "127.0.0.1:8187")
                .body(Body::empty())
                .unwrap();
            let status = owner.app.clone().oneshot(request).await.unwrap().status();
            assert!(matches!(status, S::NOT_FOUND | S::METHOD_NOT_ALLOWED));
        }
    }
}

#[tokio::test]
async fn both_apis_page_filter_and_mutate_only_the_recipient_inbox() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    // Keep one read and one unread notification in a different account throughout.
    for slug in ["other-a", "other-b"] {
        db.publish(slug, "Other", "Body").await?;
        comment(&reader, slug, json!({"content":"Other inbox"})).await;
    }
    let other_id = owner.data(V1).await["items"][0]["id"].as_i64().unwrap();
    api(&owner, V1, Method::POST, &format!("/{other_id}/read")).await;
    for (index, base) in [LEGACY, V1].into_iter().enumerate() {
        for i in 1..=3 {
            let slug = format!("note-{index}-{i}");
            db.publish_as(2, &slug, "Title", "Body", None, None).await?;
            comment(&owner, &slug, json!({"content":format!("Entry {i}")})).await;
        }
        let list = api(&reader, base, Method::GET, "").await;
        assert_eq!(list["page_size"], 20);
        assert_eq!(list["page"], 1);
        assert_eq!(list["total"], 3);
        assert_eq!(list["unread_count"], 3);
        assert_eq!(list["items"].as_array().unwrap().len(), 3);
        let first = &list["items"][0];
        let id = first["id"].as_i64().unwrap();
        assert_eq!(first["level"], "info");
        assert_eq!(first["title"], "评论通知");
        assert_eq!(first["verb"], POST);
        assert_eq!(first["is_read"], false);
        assert!(first["message"].as_str().unwrap().contains("Entry 3"));
        assert!(first["created_at"].is_string() && first.get("link").is_some());
        assert_eq!(first["actor"]["id"], 1);
        assert_eq!(first["actor"]["username"], "owner");
        assert!(first["actor"].get("email").is_none());
        for (method, suffix) in [
            (Method::POST, format!("/{id}/read")),
            (Method::DELETE, format!("/{id}")),
        ] {
            call(&owner, method, &format!("{base}{suffix}"), S::NOT_FOUND).await;
        }
        counts(&reader, 3, 3).await;
        for _ in 0..2 {
            api(&reader, base, Method::POST, &format!("/{id}/read")).await;
        }
        let stats = api(&reader, base, Method::GET, "/stats").await;
        assert_eq!(stats["type_distribution"], json!({(POST):3}));
        assert_eq!(stats["read"], 1);
        assert_eq!(stats["unread"], 2);
        assert_eq!(stats["total"], 3);
        let page = api(
            &reader,
            base,
            Method::GET,
            "?unread_only=true&page=2&page_size=1",
        )
        .await;
        assert_eq!(page["page"], 2);
        assert_eq!(page["page_size"], 1);
        assert_eq!(page["total"], 2);
        assert_eq!(page["total_pages"], 2);
        assert_eq!(page["unread_count"], 2);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["id"], list["items"][2]["id"]);
        let beyond = api(&reader, base, Method::GET, "?page=4&page_size=1").await;
        assert_eq!(
            beyond,
            json!({"page":4,"page_size":1,"items":[],"total":3,"total_pages":3,"unread_count":2})
        );
        api(&reader, base, Method::DELETE, "?read_only=true").await;
        counts(&reader, 2, 2).await;
        call(
            &reader,
            Method::POST,
            &format!("{base}/{id}/read"),
            S::NOT_FOUND,
        )
        .await;
        let remove = format!("/{}", list["items"][1]["id"]);
        api(&reader, base, Method::DELETE, &remove).await;
        call(
            &reader,
            Method::DELETE,
            &format!("{base}{remove}"),
            S::NOT_FOUND,
        )
        .await;
        counts(&reader, 1, 1).await;
        api(&reader, base, Method::POST, "/read-all").await;
        counts(&reader, 1, 0).await;
        let slug = format!("later-{index}");
        db.publish_as(2, &slug, "Later", "Body", None, None).await?;
        comment(&owner, &slug, json!({"content":"Still unread"})).await;
        api(&reader, base, Method::DELETE, "").await;
        counts(&reader, 0, 0).await;
        counts(&owner, 2, 1).await;
    }
    Ok(())
}

#[tokio::test]
async fn replies_deduplicate_the_post_author_and_exclude_the_actor() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    let (writer, _) = add(&owner, "writer", "subscriber").await;
    db.publish("same", "Same author", "Body").await?;
    let root = comment(&owner, "same", json!({"content":"My own post"})).await;
    counts(&owner, 0, 0).await;
    comment(
        &reader,
        "same",
        json!({"content":"Reply once","parent_id":root}),
    )
    .await;
    counts(&owner, 1, 1).await;
    assert_eq!(owner.data(V1).await["items"][0]["verb"], REPLY);
    counts(&reader, 0, 0).await;

    db.publish("thread", "Two recipients", "Body").await?;
    let root = comment(&reader, "thread", json!({"content":"Question"})).await;
    writer
        .post(
            "/api/v1/posts/thread/comments",
            &json!({"content":"Public answer","parent_id":root}),
            S::CREATED,
        )
        .await;
    counts(&owner, 3, 3).await;
    counts(&reader, 1, 1).await;
    counts(&writer, 0, 0).await;
    for (recipient, verb) in [(&owner, POST), (&reader, REPLY)] {
        let inbox = recipient.data(V1).await;
        let row = &inbox["items"][0];
        assert_eq!(row["verb"], verb);
        assert_eq!(row["actor"]["username"], "writer");
        assert!(row["message"].as_str().unwrap().contains("Public answer"));
    }
    let stats = api(&owner, LEGACY, Method::GET, "/stats").await;
    assert_eq!(stats["type_distribution"], json!({(POST):2,(REPLY):1}));
    writer
        .submit(
            "/account/preferences",
            &[("version", "0"), ("public_profile", "true")],
            S::SEE_OTHER,
        )
        .await;
    let hidden = reader.data(V1).await;
    assert!(matches!(hidden["items"][0].get("actor"), Some(Value::Null)));
    assert!(!hidden.to_string().contains("writer"));
    assert!(
        hidden["items"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Public answer")
    );
    // The post author's own reply still belongs in the parent's inbox.
    comment(
        &owner,
        "thread",
        json!({"content":"Author reply","parent_id":root}),
    )
    .await;
    counts(&reader, 2, 2).await;
    counts(&owner, 3, 3).await;
    Ok(())
}

async fn moderate(owner: &Client, id: i64, action: &str) {
    let path = format!("/api/admin/comments/{id}/{action}");
    call(owner, Method::POST, &path, S::OK).await;
}

#[tokio::test]
async fn guest_and_parent_must_both_be_public_and_reapproval_preserves_read_state()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_router(
        rosetta::app_with_review(db.clone(), ORIGIN, Review::Required).await?,
    )
    .await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("review", "Review", "Body").await?;
    let root = comment(&reader, "review", json!({"content":"Pending question"})).await;
    counts(&owner, 0, 0).await;
    moderate(&owner, root, "reject").await;
    counts(&owner, 0, 0).await;
    moderate(&owner, root, "approve").await;
    counts(&owner, 1, 1).await;
    let guest = comment(
        &owner.visitor(),
        "review",
        json!({"content":"Guest answer","parent_id":root,"author_name":"Summer",
               "author_email":"private-marker@example.test","qq":"123456789"}),
    )
    .await;
    counts(&owner, 1, 1).await;
    counts(&reader, 0, 0).await;
    moderate(&owner, guest, "reject").await;
    counts(&owner, 1, 1).await;
    counts(&reader, 0, 0).await;
    moderate(&owner, guest, "approve").await;
    counts(&owner, 2, 2).await;
    counts(&reader, 1, 1).await;
    let inbox = reader.data(V1).await;
    let row = &inbox["items"][0];
    assert_eq!(row["verb"], REPLY);
    assert!(matches!(row.get("actor"), Some(Value::Null)));
    assert!(row["message"].as_str().unwrap().contains("Guest answer"));
    let html = reader.get(PAGE, S::OK).await;
    let raw = inbox.to_string();
    for marker in ["private-marker", "123456789", "guest_network"] {
        assert!(!raw.contains(marker) && !html.contains(marker));
    }
    let id = row["id"].as_i64().unwrap();
    api(&reader, V1, Method::POST, &format!("/{id}/read")).await;
    for (target, visible) in [(guest, 1), (root, 0)] {
        moderate(&owner, target, "reject").await;
        counts(&owner, visible, visible).await;
        counts(&reader, 0, 0).await;
        assert!(!reader.get(PAGE, S::OK).await.contains("Guest answer"));
        call(&reader, Method::DELETE, &format!("{V1}/{id}"), S::NOT_FOUND).await;
        api(&reader, LEGACY, Method::DELETE, "?read_only=true").await;
        moderate(&owner, target, "approve").await;
        counts(&owner, 2, 2).await;
        counts(&reader, 1, 0).await;
        let again = reader.data(V1).await;
        assert_eq!(again["items"][0]["id"], id);
        assert_eq!(again["items"][0]["is_read"], true);
    }
    db.withdraw("review", "base", None).await?;
    counts(&owner, 0, 0).await;
    counts(&reader, 0, 0).await;
    Ok(())
}

// Submit the fields rendered by the requested form, including its reader binding.
pub(super) fn fields<'a>(html: &'a str, path: &str, action: &str) -> Vec<(&'a str, &'a str)> {
    fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
        tag.split_once(&format!(" {name}=\""))?
            .1
            .split_once('"')
            .map(|(value, _)| value)
    }
    for form in html.split("<form").skip(1) {
        let (opening, rest) = form.split_once('>').unwrap();
        if attr(opening, "action") != Some(path) || attr(opening, "method") != Some("post") {
            continue;
        }
        let body = rest.split_once("</form>").unwrap().0;
        let inputs: Vec<_> = body
            .split('<')
            .filter(|tag| tag.starts_with("input ") || tag.starts_with("button "))
            .filter_map(|tag| {
                let tag = tag.split_once('>')?.0;
                if tag.contains(" disabled") {
                    return None;
                }
                let name = attr(tag, "name")?;
                let value = attr(tag, "value")?;
                (name != "action" || value == action).then_some((name, value))
            })
            .collect();
        if inputs
            .iter()
            .any(|&(name, value)| name == "action" && value == action)
        {
            assert!(inputs.iter().any(|(k, v)| *k == "confirm" && !v.is_empty()));
            return inputs;
        }
    }
    panic!("missing {action} form on {path}");
}

#[tokio::test]
async fn localized_inbox_submits_real_forms_and_confirms_only_read_removal() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("other", "Other", "Body").await?;
    comment(&reader, "other", json!({"content":"Separate inbox"})).await;
    for i in 1..=21 {
        let slug = format!("story-{i}");
        db.publish_as(2, &slug, "Title", "Body", None, None).await?;
        comment(
            &owner,
            &slug,
            json!({"content":format!("<b>Item-{i:02}</b> & 秋 <script>marker</script>")}),
        )
        .await;
    }
    for (prefix, lang, badge) in [
        ("", "zh-CN", "未读 21 条"),
        ("/en", "en", "21 unread"),
        ("/ja", "ja", "未読 21 件"),
        ("/zh_Hant", "zh-Hant", "未讀 21 則"),
    ] {
        let path = format!("{prefix}{PAGE}");
        owner.visitor().get(&path, S::SEE_OTHER).await;
        assert!(
            reader
                .get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&path)
        );
        let reply = reader.request(Method::GET, &path, None, None, S::OK).await;
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
        let html = reply.body;
        assert!(html.contains(&format!("<html lang=\"{lang}\"")));
        // The shared account head can load start.js. The inbox itself needs
        // no scripts and must render markup in a comment as literal text.
        assert!(html.contains("noindex, follow") && html.contains(badge));
        assert!(!html.split_once("</head>").unwrap().1.contains("<script"));
        assert!(html.contains("&lt;script&gt;marker&lt;/script&gt;"));
        assert!(html.contains("评论通知") && html.contains("&lt;b&gt;Item-21&lt;/b&gt; &amp; 秋"));
        assert!(!html.contains("<b>Item-") && !html.contains("Separate inbox"));
        assert_eq!(html.matches("Item-").count(), 20);
        assert!(!html.contains("Item-01") && html.contains("page=2"));
        assert!(html.contains("unread_only=true"));
        assert!(html.contains(&format!("{prefix}/comments/story-21/all#comment-")));
        let read = fields(&html, &path, "read");
        assert!(read.contains(&("page", "1")) && read.contains(&("unread_only", "false")));
        reader.get(&format!("{path}?page=3"), S::SEE_OTHER).await;
    }
    let path = format!("/en{PAGE}");
    for bad in ["page=0", "unread_only=maybe"] {
        reader
            .get(&format!("{path}?{bad}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    let filtered = format!("{path}?unread_only=true");
    let last = reader.get(&format!("{filtered}&page=2"), S::OK).await;
    assert!(last.contains("Item-01") && !last.contains("Item-02"));
    let read = fields(&last, &path, "read");
    assert!(read.contains(&("page", "2")) && read.contains(&("unread_only", "true")));
    owner.submit(&path, &read, S::CONFLICT).await;
    counts(&reader, 21, 21).await;
    let redirect = reader.submit(&path, &read, S::SEE_OTHER).await;
    let location = redirect.headers[header::LOCATION].to_str()?;
    assert_eq!(location, format!("{filtered}&page=2"));
    counts(&reader, 21, 20).await;
    reader
        .get(&format!("{filtered}&page=2"), S::SEE_OTHER)
        .await;
    let html = reader.get(&path, S::OK).await;
    let clear = fields(&html, &path, "clear-read");
    assert!(!clear.iter().any(|(name, _)| *name == "confirmed"));
    let confirm = reader.submit(&path, &clear, S::OK).await;
    counts(&reader, 21, 20).await;
    let yes = fields(&confirm.body, &path, "clear-read");
    assert!(yes.contains(&("confirmed", "true")));
    owner.submit(&path, &yes, S::CONFLICT).await;
    counts(&reader, 21, 20).await;
    reader.submit(&path, &yes, S::SEE_OTHER).await;
    counts(&reader, 20, 20).await;
    let html = reader.get(&path, S::OK).await;
    let delete = fields(&html, &path, "delete");
    reader.submit(&path, &delete, S::SEE_OTHER).await;
    counts(&reader, 19, 19).await;
    let html = reader.get(&path, S::OK).await;
    let all = fields(&html, &path, "read-all");
    reader.submit(&path, &all, S::SEE_OTHER).await;
    counts(&reader, 19, 0).await;
    assert!(!reader.get(&filtered, S::OK).await.contains("Item-"));
    assert!(reader.get(&path, S::OK).await.contains("Item-02"));
    counts(&owner, 1, 1).await;
    Ok(())
}
