//! Both historical envelopes and the new reviewed selection protocol.
use super::*;
use StatusCode as S;

const INDEX: &str = "/api/v1/admin/posts";
const APPLY: &str = "/api/v1/admin/posts/batch";
const ADMIN: &str = "/api/admin/posts/batch";
const STATUS: &str = "/api/blog/posts/batch-status";
const DRAFTS: &str = "/api/v1/drafts";
const DRAFT: &str = "/api/v1/drafts/first-post";
const AT: &str = "2096-03-01T07:59:59.125+08:00";

async fn live(c: &Client, slug: &str) {
    c.post(
        POSTS,
        &json!({"slug":slug,"title":slug,"body":"body"}),
        S::CREATED,
    )
    .await;
}

async fn rows(c: &Client) -> Vec<Value> {
    c.data(INDEX).await["items"].as_array().unwrap().clone()
}

fn item(row: &Value) -> Value {
    json!({"id":row["id"],"revision":row["revision"],"draft_version":row["draft_version"]})
}

async fn run(c: &Client, url: &str, body: Value, status: S) -> Value {
    let reply = c.post(url, &body, status).await;
    assert!(
        reply.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let result: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(result["success"], status.is_success());
    if !status.is_success() {
        assert!(result["error_code"].is_string());
    }
    result
}

#[tokio::test]
async fn batch_auth_origin_validation_and_missing_semantics() {
    let c = Client::installed_owner().await;
    let guest = Client {
        app: c.app.clone(),
        cookie: None,
    };
    guest.get(INDEX, S::UNAUTHORIZED).await;
    for (url, body) in [
        (ADMIN, json!({"action":"delete","post_ids":[1]})),
        (STATUS, json!({"status":"draft","post_ids":[1]})),
        (
            APPLY,
            json!({"action":"delete","items":[{"id":1,"revision":1}]}),
        ),
    ] {
        run(&guest, url, body.clone(), S::UNAUTHORIZED).await;
        c.request(Method::POST, url, None, Some(&body), S::FORBIDDEN)
            .await;
    }
    for prefix in ["", "/ja", "/en", "/zh_Hant"] {
        guest
            .get(&format!("{prefix}/admin/content/posts"), S::SEE_OTHER)
            .await;
    }
    for payload in [
        json!({"action":"pin","post_ids":[]}),
        json!({"action":"explode","post_ids":[1]}),
        json!({"action":"delete","post_ids":vec![1;101]}),
        json!({"action":"remove_tag","post_ids":[1]}),
        json!({"action":"move_category","post_ids":[1]}),
    ] {
        run(&c, ADMIN, payload, S::BAD_REQUEST).await;
    }
    run(
        &c,
        ADMIN,
        json!({"action":"pin","post_ids":[99]}),
        S::NOT_FOUND,
    )
    .await;
    run(
        &c,
        STATUS,
        json!({"status":"draft","post_ids":[]}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    run(
        &c,
        STATUS,
        json!({"status":"scheduled","post_ids":[99]}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    let none = run(
        &c,
        STATUS,
        json!({"status":"published","post_ids":[99]}),
        S::OK,
    )
    .await;
    assert_eq!(none["data"]["updated_count"], 0);
    live(&c, "first-post").await;
    let row = rows(&c).await.pop().unwrap();
    let id = &row["id"];
    let res = run(
        &c,
        ADMIN,
        json!({"action":"publish","post_ids":[id,id,999]}),
        S::OK,
    )
    .await;
    assert_eq!(res["affected_count"], 0);
    assert_eq!(res["missing_count"], 1);
    let res = run(
        &c,
        STATUS,
        json!({"status":"published","post_ids":[id,id,999]}),
        S::OK,
    )
    .await;
    assert_eq!(res["data"]["updated_count"], 1);
    assert_eq!(res["data"]["changed_count"], 0);
    let a = item(&row);
    run(
        &c,
        APPLY,
        json!({"action":"delete","items":[a,a]}),
        S::BAD_REQUEST,
    )
    .await;
    run(
        &c,
        APPLY,
        json!({"action":"delete","items":[a,{"id":999,"revision":1}]}),
        S::NOT_FOUND,
    )
    .await;
    run(
        &c,
        APPLY,
        json!({"action":"delete","items":[{"id":id}]}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(c.data(ARTICLE).await.get("revision").is_none());
    assert_eq!(c.data("/api/v1/trash").await["total"], 0);
}

#[tokio::test]
async fn events_follow_commit_noops_and_legacy_counts() {
    let (tx, mut rx) = tokio::sync::broadcast::channel(32);
    let router = rosetta::app_with_events(
        Database::connect("sqlite::memory:").await.unwrap(),
        ORIGIN,
        tx,
    )
    .await
    .unwrap();
    let c = Client::install_router(router).await;
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Draft","body":"Text"}),
        S::CREATED,
    )
    .await;
    let id = rows(&c).await[0]["id"].clone();
    let action = |action: &str| json!({"action":action,"post_ids":[id]});
    let pop = |rx: &mut tokio::sync::broadcast::Receiver<rosetta::PostEvent>| {
        let event = rx.try_recv().unwrap();
        assert_eq!(event.slug, "first-post");
        event.name
    };
    let plan = json!({"version":c.data(DRAFT).await["version"],"scheduled_at":AT});
    c.put(&format!("{DRAFT}/schedule"), &plan, S::OK).await;
    run(&c, ADMIN, action("publish"), S::OK).await;
    assert_eq!(pop(&mut rx), "post.updated");
    assert_eq!(pop(&mut rx), "post.published");
    assert_eq!(c.data("/api/v1/scheduled").await["items"], json!([]));
    assert_eq!(
        run(&c, ADMIN, action("publish"), S::OK).await["affected_count"],
        0
    );
    assert!(rx.try_recv().is_err());
    let date = c.data(ARTICLE).await["published_at"].clone();
    for op in ["pin", "unpin"] {
        let res = run(&c, ADMIN, action(op), S::OK).await;
        assert_eq!(res["affected_count"], 1);
        assert_eq!(pop(&mut rx), "post.updated");
        let repeated = run(&c, ADMIN, action(op), S::OK).await;
        assert_eq!(repeated["affected_count"], 1);
        assert_eq!(repeated["changed_count"], 0);
        assert!(rx.try_recv().is_err());
    }
    for status in ["draft", "published"] {
        let res = run(&c, STATUS, json!({"post_ids":[id],"status":status}), S::OK).await;
        assert_eq!(res["data"]["updated_count"], 1);
        assert_eq!(pop(&mut rx), "post.updated");
        if status == "published" {
            assert_eq!(pop(&mut rx), "post.published");
        }
        assert!(rx.try_recv().is_err());
    }
    assert_eq!(c.data(ARTICLE).await["published_at"], date);
    run(&c, ADMIN, action("delete"), S::OK).await;
    assert_eq!(pop(&mut rx), "post.deleted");
    live(&c, "first-post").await;
    run(&c, ADMIN, action("delete"), S::NOT_FOUND).await;
    assert_eq!(c.data(ARTICLE).await["title"], "first-post");
}

#[tokio::test]
async fn pin_and_term_operations_refresh_warm_pages_and_restore_without_new_history() {
    let c = Client::installed_owner().await;
    live(&c, "first-post").await;
    live(&c, "second-post").await;
    let id = rows(&c).await[1]["id"].clone();
    for url in [TAGS, CATEGORIES] {
        c.post(url, &json!({"name":"Field","slug":"field"}), S::CREATED)
            .await;
    }
    c.post(TAGS, &json!({"name":"Other","slug":"other"}), S::CREATED)
        .await;
    let terms = c.data(INDEX).await["terms"].clone();
    let term = |kind: &str, slug: &str| {
        terms
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == kind && r["slug"] == slug)
            .unwrap()["id"]
            .clone()
    };
    let category = term("category", "field");
    let tag = term("tag", "field");
    let other = term("tag", "other");
    let home = c.get("/", S::OK).await;
    assert!(home.find("second-post").unwrap() < home.find("first-post").unwrap());
    run(&c, ADMIN, json!({"action":"pin","post_ids":[id]}), S::OK).await;
    let home = c.get("/", S::OK).await;
    assert!(home.contains("置顶"));
    assert!(home.find("first-post").unwrap() < home.find("second-post").unwrap());
    for url in ["/categories/field", "/tags/field"] {
        assert!(!c.get(url, S::OK).await.contains("first-post"));
    }
    run(
        &c,
        ADMIN,
        json!({"action":"move_category","post_ids":[id],"category_id":tag}),
        S::NOT_FOUND,
    )
    .await;
    run(
        &c,
        ADMIN,
        json!({"action":"move_category","post_ids":[id],"category_id":category}),
        S::OK,
    )
    .await;
    let add = json!({"action":"add_tag","post_ids":[id],"tag_ids":[tag,other,tag]});
    run(&c, ADMIN, add.clone(), S::OK).await;
    assert_eq!(run(&c, ADMIN, add, S::OK).await["changed_count"], 0);
    for url in [
        "/categories/field",
        "/tags/field",
        "/posts?category=field&tag=field",
        "/rss.xml?tag=field",
    ] {
        assert!(c.get(url, S::OK).await.contains("first-post"));
    }
    run(
        &c,
        ADMIN,
        json!({"action":"remove_tag","post_ids":[id],"tag_ids":[tag]}),
        S::OK,
    )
    .await;
    assert!(!c.get("/tags/field", S::OK).await.contains("first-post"));
    let article = c.data(ARTICLE).await;
    assert_eq!(article["tags"].as_array().unwrap().len(), 1);
    assert_eq!(article["tags"][0]["slug"], "other");
    assert_eq!(c.data(REVISIONS).await["items"], json!([]));
    run(&c, ADMIN, json!({"action":"delete","post_ids":[id]}), S::OK).await;
    let tid = c.data("/api/v1/trash").await["items"][0]["id"]
        .as_i64()
        .unwrap();
    c.post(&format!("/api/v1/trash/{tid}/restore"), &json!({}), S::OK)
        .await;
    assert_eq!(c.data(ARTICLE).await, article);
}

#[tokio::test]
async fn changed_approval_and_changed_base_reject_the_entire_selection() {
    let c = Client::installed_owner().await;
    live(&c, "first-post").await;
    let date = c.data(ARTICLE).await["published_at"].clone();
    let v = c.data(&format!("{ARTICLE}/edit")).await["version"].clone();
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Private","body":"Revision","base_version":v}),
        S::CREATED,
    )
    .await;
    c.post(
        DRAFTS,
        &json!({"slug":"other","title":"Other","body":"Text"}),
        S::CREATED,
    )
    .await;
    let before = rows(&c).await;
    let payload = |rows: &[Value]| json!({"action":"publish","items":rows.iter().map(item).collect::<Vec<_>>()});
    let private = c.data(DRAFT).await;
    c.put(
        &format!("{DRAFT}/schedule"),
        &json!({"version":private["version"],"scheduled_at":AT}),
        S::OK,
    )
    .await;
    let stale = run(&c, APPLY, payload(&before), S::CONFLICT).await;
    assert_eq!(stale["error_code"], "DRAFT_CHANGED");
    let list = rows(&c).await;
    let id = &list.iter().find(|v| v["slug"] == "first-post").unwrap()["id"];
    run(
        &c,
        STATUS,
        json!({"status":"published","post_ids":[id]}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(ARTICLE).await["title"], "first-post");
    assert!(c.data(DRAFT).await["scheduled_at"].is_null());
    c.put(ARTICLE, &json!({"title":"New base","body":"edited"}), S::OK)
        .await;
    let stale = run(&c, APPLY, payload(&rows(&c).await), S::CONFLICT).await;
    assert_eq!(stale["error_code"], "POST_CHANGED");
    c.get("/api/v1/posts/other", S::NOT_FOUND).await;
    let draft = c.data(DRAFT).await;
    c.put(DRAFT,&json!({"version":draft["version"],"base_version":draft["current_version"],"title":"Reviewed","body":"ok"}),S::OK).await;
    let commit = payload(&rows(&c).await);
    let result = run(&c, APPLY, commit.clone(), S::OK).await;
    assert_eq!(result["data"]["affected_count"], 2);
    run(&c, APPLY, commit, S::CONFLICT).await;
    assert_eq!(c.data(ARTICLE).await["published_at"], date);
    let rev = c.data(REVISIONS).await;
    assert_eq!(rev["items"][0]["title"], "New base");
    assert_eq!(rev["items"].as_array().unwrap().len(), 2);
    assert_eq!(c.data(DRAFTS).await["total"], 0);
}

#[tokio::test]
async fn incomplete_draft_aborts_publish_and_draft_status_cancels_schedule() {
    let c = Client::installed_owner().await;
    for (slug, body) in [("first-post", "text"), ("second", "")] {
        c.post(
            DRAFTS,
            &json!({"slug":slug,"title":"Saved","body":body}),
            S::CREATED,
        )
        .await;
    }
    c.put(
        &format!("{DRAFT}/schedule"),
        &json!({"version":c.data(DRAFT).await["version"],"scheduled_at":AT}),
        S::OK,
    )
    .await;
    let items: Vec<_> = rows(&c).await.iter().map(item).collect();
    let res = run(
        &c,
        APPLY,
        json!({"items":items,"action":"publish"}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(res["error_code"], "INCOMPLETE_POST");
    assert_eq!(
        c.data("/api/v1/scheduled").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    c.get(ARTICLE, S::NOT_FOUND).await;
    let res = run(&c, APPLY, json!({"items":items,"action":"draft"}), S::OK).await;
    assert_eq!(res["data"]["unchanged_count"], 1);
    assert_eq!(c.data("/api/v1/scheduled").await["items"], json!([]));
    assert_eq!(c.data(DRAFTS).await["total"], 2);
}

#[tokio::test]
async fn native_review_is_read_only_and_confirm_checks_exactly_the_displayed_rows() {
    let c = Client::installed_owner().await;
    live(&c, "first-post").await;
    live(&c, "second").await;
    let current = rows(&c).await;
    let token = |r: &Value| format!("{}.{}.0", r["id"], r["revision"]);
    let a = token(&current[0]);
    let b = token(&current[1]);
    for (prefix, title, confirm) in [
        ("", "批量操作", "确认操作"),
        ("/en", "Bulk actions", "Confirm"),
        ("/ja", "一括操作", "確定"),
        ("/zh_Hant", "批次操作", "確認操作"),
    ] {
        let path = format!("{prefix}/admin/content/posts");
        let html = c.get(&path, S::OK).await;
        assert!(html.contains(title) && html.contains(&a) && html.contains(&b));
        let review = c
            .submit(
                &path,
                &[("item", &a), ("action", "delete"), ("intent", "review")],
                S::OK,
            )
            .await;
        assert!(review.body.contains(confirm) && review.body.contains(&a));
        assert!(!review.body.contains(&b));
        assert!(review.body.contains("30"));
        assert!(review.body.contains(&format!("action=\"{path}\"")));
        c.submit(
            &path,
            &[("action", "delete"), ("intent", "review")],
            S::BAD_REQUEST,
        )
        .await;
        c.submit(
            &path,
            &[
                ("item", &a),
                ("action", "delete"),
                ("intent", "review"),
                ("intent", "confirm"),
            ],
            S::BAD_REQUEST,
        )
        .await;
    }
    assert_eq!(c.data("/api/v1/trash").await["total"], 0);
    let fields = [
        ("item", a.as_str()),
        ("item", b.as_str()),
        ("action", "delete"),
        ("intent", "confirm"),
    ];
    let path = "/en/admin/content/posts";
    c.put(
        ARTICLE,
        &json!({"title":"Updated","body":"Concurrent"}),
        S::OK,
    )
    .await;
    let stale = c.submit(path, &fields, S::CONFLICT).await;
    assert!(stale.body.contains("No changes made"));
    assert_eq!(rows(&c).await.len(), 2);
    let fresh = rows(&c).await;
    let first = token(&fresh[0]);
    let second = token(&fresh[1]);
    let fields = [
        ("item", first.as_str()),
        ("item", second.as_str()),
        ("action", "delete"),
        ("intent", "confirm"),
    ];
    let done = c.submit(path, &fields, S::SEE_OTHER).await;
    assert_eq!(
        done.headers[header::LOCATION],
        "/en/admin/content/posts?changed=2&skipped=0"
    );
    c.submit(path, &fields, S::NOT_FOUND).await;
    assert_eq!(c.data("/api/v1/trash").await["total"], 2);
}
