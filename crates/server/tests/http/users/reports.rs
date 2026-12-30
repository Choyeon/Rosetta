use super::history::call;
use super::*;

const LEGACY: &str = "/api/comments/1/report";
const NEW: &str = "/api/v1/comments/1/report";
const ADMIN: &str = "/api/admin/comments/reports";
const QUEUE: &str = "/api/v1/admin/comments/reports";
const REVIEW: &str = "/api/v1/admin/comments?reported_only=true";
const PAGE: &str = "/admin/interaction/comments";

async fn setup() -> anyhow::Result<(Database, Client, Client)> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Title <em>", "PrivateMarker").await?;
    owner
        .post(
            "/api/v1/posts/note/comments",
            &json!({"content":"界".repeat(121)}),
            S::CREATED,
        )
        .await;
    reader
        .post(
            "/api/v1/posts/note/comments",
            &json!({"content":"Reply","parent_id":1}),
            S::CREATED,
        )
        .await;
    Ok((db, owner, reader))
}

async fn decide(c: &Client, path: &str, body: Value, expected: S) -> Value {
    value(
        c.request(Method::PATCH, path, Some(ORIGIN), Some(&body), expected)
            .await,
    )
}

#[tokio::test]
async fn reports_keep_receipts_private_and_clear_only_the_last_open_flag() -> anyhow::Result<()> {
    let (_, owner, reader) = setup().await?;
    let guest = owner.visitor();
    let public = "/api/v1/posts/note/comments";
    let before = guest.data(public).await;
    let input = json!({"reason":"abuse","detail":"  <tag>&  "});
    let a = value(guest.post(LEGACY, &input, S::CREATED).await);
    assert_eq!(a.as_object().unwrap().len(), 5);
    assert_eq!(a["duplicate"], false);
    assert_eq!(a["status"], "open");
    let duplicate = value(guest.post(NEW, &json!({"reason":"other"}), S::OK).await);
    assert_eq!(duplicate["data"]["duplicate"], true);
    assert_eq!(duplicate["data"]["id"], a["id"]);
    let b = value(
        reader
            .post(NEW, &json!({"reason":"spam"}), S::CREATED)
            .await,
    );
    assert_ne!(b["data"]["id"], a["id"]);
    assert_eq!(
        value(reader.post(LEGACY, &input, S::OK).await)["duplicate"],
        true
    );
    let list = call(&owner, Method::GET, ADMIN, S::OK).await;
    assert_eq!(
        list["counts"],
        json!({"open":2,"handled":0,"dismissed":0,"total":2})
    );
    let first = &list["items"][1];
    assert_eq!(first["id"], a["id"]);
    assert_eq!(first["reason"], "abuse");
    assert_eq!(first["detail"], "<tag>&");
    assert_eq!(first["post_slug"], "note");
    assert_eq!(first["comment_excerpt"], format!("{}…", "界".repeat(120)));
    assert!(first["reporter_name"].is_null() && first["handled_at"].is_null());
    assert_eq!(list["items"][0]["reporter_name"], "reader");
    assert_eq!(
        list["items"][0]["reporter_user_id"],
        reader.data(ME).await["id"]
    );
    assert_eq!(
        owner.data(&format!("{QUEUE}?page=2&page_size=1")).await["items"][0],
        *first
    );
    let filtered = owner
        .data(&format!("{REVIEW}&status=approved&keyword=%E7%95%8C"))
        .await;
    assert_eq!(filtered["total"], 1);
    assert!(filtered["items"][0]["reported_at"].is_string());
    let patch = format!("{ADMIN}/{}", a["id"]);
    let handled = decide(&owner, &patch, json!({"status":"handled"}), S::OK).await;
    assert_eq!(handled["comment_reported"], true);
    assert!(handled["handled_by"].is_string() && handled["handled_at"].is_string());
    assert_eq!(owner.data(REVIEW).await["total"], 1);
    let other = format!("{QUEUE}/{}", b["data"]["id"]);
    let dismissed = decide(&owner, &other, json!({"status":"dismissed"}), S::OK).await;
    assert_eq!(dismissed["data"]["comment_reported"], false);
    assert_eq!(owner.data(REVIEW).await["total"], 0);
    assert_eq!(owner.data(QUEUE).await["total_pages"], 0);
    assert_eq!(
        owner.data(QUEUE).await["counts"],
        json!({"open":0,"handled":1,"dismissed":1,"total":2})
    );
    assert_eq!(guest.data(public).await, before);
    let fresh = value(guest.post(LEGACY, &input, S::CREATED).await);
    assert_ne!(fresh["id"], a["id"]);
    assert_eq!(
        decide(&owner, &patch, json!({"status":"dismissed"}), S::OK).await["comment_reported"],
        true
    );
    Ok(())
}

#[tokio::test]
async fn reports_check_identity_origin_windows_and_validation_before_writing() -> anyhow::Result<()>
{
    let (db, owner, reader) = setup().await?;
    let guest = reader.visitor();
    for path in [ADMIN, QUEUE] {
        for (who, status) in [(&guest, S::UNAUTHORIZED), (&reader, S::FORBIDDEN)] {
            call(who, Method::GET, &format!("{path}?page=0"), status).await;
            decide(
                who,
                &format!("{path}/1"),
                json!({"status":"handled"}),
                status,
            )
            .await;
        }
        for q in ["page=0", "page_size=101", "status=approved", "status="] {
            call(
                &owner,
                Method::GET,
                &format!("{path}?{q}"),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        }
        let missing = format!("{path}/99");
        assert_eq!(
            decide(&owner, &missing, json!({"status":"handled"}), S::NOT_FOUND).await["error_code"],
            "REPORT_NOT_FOUND"
        );
        decide(
            &owner,
            &missing,
            json!({"status":"open"}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        owner
            .request(
                Method::PATCH,
                &missing,
                None,
                Some(&json!({"status":"handled"})),
                S::FORBIDDEN,
            )
            .await;
    }
    let ok = json!({"reason":"other","detail":"🌿".repeat(500)});
    guest
        .request(Method::POST, LEGACY, None, Some(&ok), S::FORBIDDEN)
        .await;
    for path in [LEGACY, NEW] {
        assert_eq!(
            value(owner.post(path, &ok, S::BAD_REQUEST).await)["error_code"],
            "SELF_REPORT"
        );
    }
    for bad in [
        json!({"reason":"spam","detail":"界".repeat(501)}),
        json!({"reason":"unknown"}),
        json!({"reason":"abuse","status":"handled"}),
        json!(["spam", null]),
    ] {
        guest.post(LEGACY, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(owner.data(QUEUE).await["total"], 0);
    guest.post(NEW, &ok, S::CREATED).await;
    db.withdraw("note", "base", None).await?;
    for (path, code) in [(LEGACY, "NOT_FOUND"), (NEW, "COMMENT_NOT_FOUND")] {
        assert_eq!(
            value(guest.post(path, &ok, S::NOT_FOUND).await)["error_code"],
            code
        );
    }
    owner.post("/api/comments/2/report", &ok, S::CREATED).await;
    Ok(())
}

#[tokio::test]
async fn reports_limit_is_shared_across_form_languages_and_both_versions_only() -> anyhow::Result<()>
{
    let (_, owner, reader) = setup().await?;
    let guest = owner.visitor();
    let data = json!({"reason":"spam"});
    for i in 0..10 {
        guest
            .post(
                if i % 2 == 0 { NEW } else { LEGACY },
                &data,
                if i == 0 { S::CREATED } else { S::OK },
            )
            .await;
    }
    let retry = reader.post(NEW, &data, S::TOO_MANY_REQUESTS).await;
    assert!(
        (1..=60).contains(
            &retry.headers[header::RETRY_AFTER]
                .to_str()?
                .parse::<u64>()?
        )
    );
    assert_eq!(value(retry)["error_code"], "RATE_LIMIT_EXCEEDED");
    reader
        .submit(
            "/en/comments/note/report",
            &[("id", "1")],
            S::TOO_MANY_REQUESTS,
        )
        .await;
    call(&guest, Method::POST, "/api/comments/1/like", S::OK).await;
    assert_eq!(owner.data(QUEUE).await["total"], 1);
    Ok(())
}

#[tokio::test]
async fn reports_native_forms_follow_the_reader_thread_language_and_admin_tabs()
-> anyhow::Result<()> {
    let (_, owner, reader) = setup().await?;
    let guest = owner.visitor();
    let path = "/en/comments/note?thread=1";
    let html = guest.get(path, S::OK).await;
    assert_eq!(html.matches("class=\"report-form\"").count(), 2);
    assert_eq!(
        reader
            .get(path, S::OK)
            .await
            .matches("class=\"report-form\"")
            .count(),
        1
    );
    let signed = owner.get(path, S::OK).await;
    let stamp = signed
        .split_once("class=\"report-form\"")
        .unwrap()
        .1
        .split_once("name=\"confirm\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let form = [
        ("id", "2"),
        ("page", "1"),
        ("thread", "1"),
        ("confirm", stamp),
        ("reason", "offtopic"),
        ("detail", "<tag>&"),
    ];
    let post = "/en/comments/note/report";
    reader.submit(post, &form, S::CONFLICT).await;
    for key in ["reported", "duplicate"] {
        let saved = owner.submit(post, &form, S::SEE_OTHER).await;
        assert_eq!(
            saved.headers[header::LOCATION],
            format!("/en/comments/note?{key}=2&thread=1#comment-2")
        );
    }
    for (prefix, title) in [
        ("", "评论举报"),
        ("/en", "Comment reports"),
        ("/ja", "コメントの通報"),
        ("/zh_Hant", "評論檢舉"),
    ] {
        let url = format!("{prefix}{PAGE}/reports");
        let queue = owner.get(&url, S::OK).await;
        assert!(queue.contains(title) && queue.contains("&lt;tag&gt;&amp;"));
        assert!(!queue.contains("PrivateMarker") && !queue.contains("<tag>"));
        let review = owner
            .get(&format!("{prefix}{PAGE}?reported_only=true"), S::OK)
            .await;
        assert!(
            review.contains(&url)
                && review.contains("data-id=\"2\"")
                && !review.contains("data-id=\"1\"")
        );
        assert!(review.contains("status=approved&amp;reported_only=true"));
        assert!(
            !guest
                .get(&format!("{prefix}/comments/note"), S::OK)
                .await
                .contains("&lt;tag&gt;")
        );
    }
    let target = format!("{PAGE}/reports?status=open&page_size=1");
    let mut decision = [("reviewer", "2"), ("id", "1"), ("status", "dismissed")];
    owner.submit(&target, &decision, S::CONFLICT).await;
    decision[0] = ("reviewer", "1");
    assert_eq!(
        owner.submit(&target, &decision, S::SEE_OTHER).await.headers[header::LOCATION],
        target
    );
    assert_eq!(owner.data(QUEUE).await["counts"]["dismissed"], 1);
    Ok(())
}
