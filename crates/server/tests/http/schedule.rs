//! Exercise the real router and worker against isolated SQLite installations.

use super::*;
use StatusCode as S;
use rosetta_database::DraftInput;

const QUEUE: &str = "/api/v1/scheduled";
const DRAFTS: &str = "/api/v1/drafts";
const DRAFT: &str = "/api/v1/drafts/first-post";
const PLAN: &str = "/api/v1/drafts/first-post/schedule";
const EDIT: &str = "/admin/drafts/first-post/edit";
const WHEN: &str = "2096-03-01T07:59:59.125+08:00";
const UTC: &str = "2096-02-29T23:59:59.125000000Z";
const PAST: &str = "2024-02-29T23:59:59.999999999Z";

async fn create(c: &Client) -> Value {
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Embargo","body":"Only a draft"}),
        S::CREATED,
    )
    .await;
    c.data(DRAFT).await
}

#[tokio::test]
async fn only_owner_can_approve_complete_drafts_and_stale_actions_do_nothing() {
    let c = Client::installed_owner().await;
    let visitor = c.visitor();
    let draft = create(&c).await;
    let token = &draft["version"];
    let payload = json!({"version":token,"scheduled_at":WHEN});
    visitor.get(QUEUE, S::UNAUTHORIZED).await;
    visitor.get("/admin/scheduled", S::SEE_OTHER).await;
    for (method, data) in [
        (Method::PUT, payload.clone()),
        (Method::DELETE, json!({"version":token})),
    ] {
        visitor
            .request(
                method.clone(),
                PLAN,
                Some(ORIGIN),
                Some(&data),
                S::UNAUTHORIZED,
            )
            .await;
        c.request(method, PLAN, None, Some(&data), S::FORBIDDEN)
            .await;
    }
    for bad in [
        json!({"version":token,"scheduled_at":"2099-02-29T01:00"}),
        json!({"scheduled_at":WHEN}),
        json!({"version":token,"scheduled_at":WHEN,"status":"draft"}),
    ] {
        c.put(PLAN, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    c.put(PLAN, &payload, S::OK).await;
    let waiting = c.data(DRAFT).await;
    assert_eq!(waiting["scheduled_at"], UTC);
    assert_eq!(waiting["saved_at"], draft["saved_at"]);
    assert_ne!(&waiting["version"], token);
    let queue = c.data(QUEUE).await;
    assert_eq!(queue["items"][0]["version"], waiting["version"]);
    assert!(queue["items"][0].get("body").is_none());
    c.put(PLAN, &payload, S::CONFLICT).await;
    c.put(
        DRAFT,
        &json!({"version":token,"title":"Wrong","body":""}),
        S::CONFLICT,
    )
    .await;
    c.post(
        &format!("{DRAFT}/publish"),
        &json!({"version":token}),
        S::CONFLICT,
    )
    .await;
    c.request(
        Method::DELETE,
        PLAN,
        Some(ORIGIN),
        Some(&json!({"version":token})),
        S::CONFLICT,
    )
    .await;
    c.request(
        Method::DELETE,
        DRAFT,
        Some(ORIGIN),
        Some(&json!({"version":token})),
        S::CONFLICT,
    )
    .await;
    assert_eq!(c.data(DRAFT).await, waiting);
    c.put(
        DRAFT,
        &json!({"version":waiting["version"],"title":"Partial","body":""}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(QUEUE).await["items"], json!([]));
    let v = c.data(DRAFT).await;
    assert!(v["scheduled_at"].is_null());
    c.put(
        PLAN,
        &json!({"version":v["version"],"scheduled_at":WHEN}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    visitor.get(ARTICLE, S::NOT_FOUND).await;
}

#[tokio::test]
async fn four_languages_can_schedule_reschedule_cancel_and_publish_without_scripts() {
    let c = Client::installed_owner().await;
    create(&c).await;
    for (prefix, title) in [
        ("", "待发布"),
        ("/en", "Scheduled"),
        ("/ja", "公開予約"),
        ("/zh_Hant", "待發佈"),
    ] {
        let path = format!("{prefix}/admin/drafts/first-post/schedule");
        let list = format!("{prefix}/admin/scheduled");
        let html = c.get(&format!("{prefix}{EDIT}"), S::OK).await;
        assert!(html.contains(&path));
        let token = c.data(DRAFT).await["version"].to_string();
        let bad = c
            .submit(
                &path,
                &[
                    ("version", &token),
                    ("action", "schedule"),
                    ("scheduled_at", "2020-01-01T00:00"),
                ],
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        assert!(bad.body.contains("UTC"));
        let reply = c
            .submit(
                &path,
                &[
                    ("version", &token),
                    ("action", "schedule"),
                    ("scheduled_at", "2096-02-29T22:33"),
                ],
                S::SEE_OTHER,
            )
            .await;
        assert_eq!(
            reply.headers[header::LOCATION],
            format!("{list}?notice=saved")
        );
        let first = c.data(DRAFT).await;
        let v = first["version"].to_string();
        assert_eq!(first["scheduled_at"], "2096-02-29T22:33:00.000000000Z");
        let html = c.get(&list, S::OK).await;
        for part in [
            title,
            &path,
            "Embargo",
            "2096-02-29 22:33:00 UTC",
            "noindex, follow",
        ] {
            assert!(html.contains(part), "{part}");
        }
        c.submit(
            &path,
            &[
                ("version", &v),
                ("action", "schedule"),
                ("scheduled_at", "2096-02-29T23:59:59"),
            ],
            S::SEE_OTHER,
        )
        .await;
        c.submit(&path, &[("version", &v), ("action", "cancel")], S::CONFLICT)
            .await;
        c.submit(
            &path,
            &[("version", &v), ("action", "publish")],
            S::CONFLICT,
        )
        .await;
        let changed = c.data(DRAFT).await;
        assert_eq!(changed["scheduled_at"], "2096-02-29T23:59:59.000000000Z");
        let reply = c
            .submit(
                &path,
                &[
                    ("version", &changed["version"].to_string()),
                    ("action", "cancel"),
                ],
                S::SEE_OTHER,
            )
            .await;
        assert_eq!(
            reply.headers[header::LOCATION],
            format!("{list}?notice=cancelled")
        );
        assert!(c.data(DRAFT).await["scheduled_at"].is_null());
        c.get(ARTICLE, S::NOT_FOUND).await;
    }
    let version = c.data(DRAFT).await["version"].clone();
    c.put(PLAN, &json!({"version":version,"scheduled_at":WHEN}), S::OK)
        .await;
    let version = c.data(DRAFT).await["version"].to_string();
    c.submit(
        "/admin/drafts/first-post/schedule",
        &[("version", &version), ("action", "publish")],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(c.data(ARTICLE).await["title"], "Embargo");
    assert_eq!(c.data(QUEUE).await["items"], json!([]));
}

#[tokio::test]
async fn two_scans_consume_one_draft_and_invalidate_every_warm_document() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let r = c.visitor();
    for url in [CATEGORIES, TAGS] {
        c.post(url, &json!({"slug":"field","name":"Field"}), S::CREATED)
            .await;
    }
    c.post(DRAFTS,&json!({"slug":"first-post","title":"Embargo","body":"Secret","tags":["field"],"category":"field"}),S::CREATED).await;
    let v = c.data(DRAFT).await["version"].clone();
    c.put(PLAN, &json!({"version":v,"scheduled_at":WHEN}), S::OK)
        .await;
    let paths = [
        "/",
        "/en/posts",
        "/posts?category=field&tag=field",
        "/categories/field",
        "/ja/tags/field",
        "/archive",
        "/rss.xml",
        "/rss.xml?lang=ja&tag=field",
    ];
    for path in paths {
        assert!(!r.get(path, S::OK).await.contains("Embargo"), "{path}");
    }
    assert!(
        !r.get("/sitemap.xml", S::OK)
            .await
            .contains("/posts/first-post")
    );
    assert_eq!(r.data(CATEGORY).await["count"], 0);
    assert_eq!(r.data(TAG).await["count"], 0);
    r.get("/posts/first-post", S::NOT_FOUND).await;
    let v = db.draft_version("first-post").await.unwrap().unwrap();
    db.schedule_draft("first-post", v, Some(PAST))
        .await
        .unwrap()
        .unwrap();
    r.get(QUEUE, S::UNAUTHORIZED).await;
    r.get(ARTICLE, S::NOT_FOUND).await;
    let (a, b) = tokio::join!(c.data(QUEUE), c.data(QUEUE));
    assert_eq!(a["items"], json!([]));
    assert_eq!(a, b);
    let original = r.data(ARTICLE).await;
    assert_eq!(original["published_at"], "2024-02-29 23:59:59");
    assert_eq!(r.data(CATEGORY).await["count"], 1);
    assert_eq!(r.data(TAG).await["count"], 1);
    for path in paths
        .into_iter()
        .chain(["/archive/2024", "/archive/2024/02", "/posts/first-post"])
    {
        assert!(r.get(path, S::OK).await.contains("Embargo"), "{path}");
    }
    assert!(
        r.get("/sitemap.xml", S::OK)
            .await
            .contains("/posts/first-post")
    );
    let base = c.data(&format!("{ARTICLE}/edit")).await["version"].clone();
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Replacement","body":"Edited","base_version":base}),
        S::CREATED,
    )
    .await;
    let v = db.draft_version("first-post").await.unwrap().unwrap();
    db.schedule_draft("first-post", v, Some("2025-01-01T00:00:00.000000000Z"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.data(ARTICLE).await, original);
    let _ = tokio::join!(c.data(QUEUE), c.get("/admin/scheduled", S::OK));
    assert_eq!(
        c.data(REVISIONS).await["items"].as_array().unwrap().len(),
        1
    );
    assert_eq!(c.data(REVISIONS).await["items"][0]["title"], "Embargo");
    assert_eq!(
        r.data(ARTICLE).await["published_at"],
        original["published_at"]
    );
    for path in paths
        .into_iter()
        .chain(["/archive/2024/02", "/posts/first-post"])
    {
        assert!(r.get(path, S::OK).await.contains("Replacement"), "{path}");
    }
}

#[tokio::test]
async fn startup_drains_multiple_batches_without_skipping_ties_or_blocking_on_a_bad_row() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.install("Notes", "owner", "test-hash").await.unwrap();
    for i in 0..53 {
        let slug = format!("item-{i:02}");
        let v = db
            .save_draft(
                DraftInput {
                    slug: &slug,
                    title: "Batch",
                    body: if i == 0 { "" } else { "Text" },
                    base_version: None,
                    tags: &[],
                    category: None,
                },
                None,
            )
            .await
            .unwrap()
            .unwrap();
        db.schedule_draft(&slug, v, Some(if i == 52 { UTC } else { PAST }))
            .await
            .unwrap()
            .unwrap();
    }
    for _ in 0..2 {
        let _app = rosetta::app(db.clone(), ORIGIN).await.unwrap();
        assert_eq!(db.post_count().await.unwrap(), 51);
        assert_eq!(db.scheduled(10, 0).await.unwrap().len(), 2);
        assert_eq!(
            db.post("item-51").await.unwrap().unwrap().published_at,
            "2024-02-29 23:59:59"
        );
        assert!(db.post("item-52").await.unwrap().is_none());
    }
}

#[tokio::test]
async fn api_past_time_releases_immediately_but_a_stale_editor_cannot_bypass_approval() {
    let c = Client::installed_owner().await;
    let draft = create(&c).await;
    c.put(
        PLAN,
        &json!({"version":draft["version"],"scheduled_at":"2025-01-01T08:59:59+09:00"}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(ARTICLE).await["published_at"], "2024-12-31 23:59:59");
    let base = c.data(&format!("{ARTICLE}/edit")).await["version"].clone();
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Pending","body":"Replacement","base_version":base}),
        S::CREATED,
    )
    .await;
    let v = c.data(DRAFT).await["version"].clone();
    c.put(PLAN, &json!({"version":v,"scheduled_at":WHEN}), S::OK)
        .await;
    c.submit(
        "/admin/posts/first-post/edit",
        &[
            ("title", "Stale"),
            ("body", "Stale"),
            ("intent", "publish"),
            ("version", base.as_str().unwrap()),
        ],
        S::CONFLICT,
    )
    .await;
    let waiting = c.data(DRAFT).await;
    assert_eq!(waiting["scheduled_at"], UTC);
    c.put(
        ARTICLE,
        &json!({"title":"External","body":"Different"}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(QUEUE).await["items"], json!([]));
    let stale = c.data(DRAFT).await;
    assert_ne!(stale["version"], waiting["version"]);
    c.put(
        PLAN,
        &json!({"version":stale["version"],"scheduled_at":WHEN}),
        S::CONFLICT,
    )
    .await;
    assert_eq!(c.data(ARTICLE).await["title"], "External");
}
