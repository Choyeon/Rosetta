//! Publication, withdrawal, recovery and permanent deletion over the real router.

use super::*;
use StatusCode as S;

const TRASH: &str = "/api/v1/trash";
const WITHDRAW: &str = "/api/v1/posts/first-post/withdraw";
const EDIT: &str = "/api/v1/posts/first-post/edit";
const DRAFT: &str = "/api/v1/drafts/first-post";
const DRAFTS: &str = "/api/v1/drafts";
const PUBLISH: &str = "/api/v1/drafts/first-post/publish";
const FORM: &str = "/admin/drafts/first-post/edit";

#[tokio::test]
async fn all_trash_controls_require_the_owner_and_same_origin_writes() {
    let c = Client::installed_owner().await;
    let reader = c.visitor();
    reader.get(TRASH, S::UNAUTHORIZED).await;
    for (method, path, body) in [
        (Method::DELETE, ARTICLE, json!({"version":"x"})),
        (Method::POST, WITHDRAW, json!({"version":"x"})),
        (Method::POST, "/api/v1/trash/1/restore", json!({})),
        (
            Method::DELETE,
            "/api/v1/trash/1",
            json!({"confirm":"purge"}),
        ),
        (
            Method::DELETE,
            TRASH,
            json!({"confirm":"empty","through_id":1}),
        ),
    ] {
        reader
            .request(
                method.clone(),
                path,
                Some(ORIGIN),
                Some(&body),
                S::UNAUTHORIZED,
            )
            .await;
        c.request(method, path, None, Some(&body), S::FORBIDDEN)
            .await;
    }
    c.post(POSTS, &article(), S::CREATED).await;
    c.delete(ARTICLE).await;
    let id = c.data(TRASH).await["through_id"].clone();
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let url = format!("{prefix}/admin/trash");
        let redir = reader
            .request(Method::GET, &url, None, None, S::SEE_OTHER)
            .await;
        assert_eq!(redir.headers[header::LOCATION], format!("{prefix}/login"));
        let response = c.request(Method::GET, &url, None, None, S::OK).await;
        assert_eq!(response.headers[header::CACHE_CONTROL], "no-store, private");
        assert!(response.body.contains("noindex, follow"));
        assert!(!response.body.contains("canonical"));
        for action in ["restore", "purge"] {
            let path = format!("{url}/{id}/{action}");
            assert!(response.body.contains(&format!("action=\"{path}\"")));
            reader
                .request(Method::POST, &path, Some(ORIGIN), None, S::SEE_OTHER)
                .await;
            c.request(Method::POST, &path, None, None, S::FORBIDDEN)
                .await;
        }
    }
    assert_eq!(c.data(TRASH).await["total"], 1);
}

#[tokio::test]
async fn permanent_deletion_needs_confirmation_and_a_stale_empty_form_spares_new_arrivals() {
    let c = Client::installed_owner().await;
    for n in 0..21 {
        c.post(
            POSTS,
            &json!({"title":format!("Test {n}"),"slug":"first-post","body":"Body"}),
            S::CREATED,
        )
        .await;
        c.delete(ARTICLE).await;
    }
    let first = c.data(TRASH).await;
    assert_eq!(first["more"], true);
    assert_eq!(first["total"], 21);
    assert_eq!(first["items"][0]["title"], "Test 20");
    let second = c.data(&format!("{TRASH}?page=2")).await;
    assert_eq!(second["items"][0]["title"], "Test 0");
    assert_eq!(second["more"], false);
    assert_eq!(second["through_id"], 0);
    c.get("/admin/trash?page=3", S::NOT_FOUND).await;
    c.get("/api/v1/trash?page=0", S::NOT_FOUND).await;
    let html = c.get("/en/admin/trash?page=2", S::OK).await;
    assert!(html.contains("href=\"/ja/admin/trash?page=2\""));
    assert!(!html.contains("name=\"through_id\""));

    let item = format!("{TRASH}/{}", second["items"][0]["id"]);
    let empty = json!({"through_id":first["through_id"],"confirm":"empty"});
    let purge = json!({"confirm":"purge"});
    for (path, body) in [
        (TRASH, &purge),
        (&item, &empty),
        (&item, &json!({"confirm":"no"})),
    ] {
        c.request(
            Method::DELETE,
            path,
            Some(ORIGIN),
            Some(body),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert_eq!(c.data(TRASH).await["total"], 21);
    c.request(Method::DELETE, &item, Some(ORIGIN), Some(&purge), S::OK)
        .await;
    c.post(&format!("{item}/restore"), &json!({}), S::NOT_FOUND)
        .await;
    c.post(POSTS, &article(), S::CREATED).await;
    c.delete(ARTICLE).await;
    let cleared = c
        .request(Method::DELETE, TRASH, Some(ORIGIN), Some(&empty), S::OK)
        .await;
    assert_eq!(
        serde_json::from_str::<Value>(&cleared.body).unwrap()["data"]["deleted"],
        20
    );
    let left = c.data(TRASH).await;
    assert_eq!(left["total"], 1);
    assert_eq!(left["items"][0]["title"], "First edition");
}

#[tokio::test]
async fn native_withdraw_trash_and_restore_only_republish_on_explicit_submit() {
    let c = Client::installed_owner().await;
    c.post(POSTS, &article(), S::CREATED).await;
    let original = c.data(EDIT).await;
    let version = original["version"].as_str().unwrap();
    let dir = "/ja/admin/posts/first-post";
    let response = c
        .submit(
            &format!("{dir}/withdraw"),
            &[("version", version)],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(response.headers[header::LOCATION], format!("/ja{FORM}"));
    let draft = c.data(DRAFT).await;
    let token = draft["version"].to_string();
    let before = [
        ("version", draft["current_version"].as_str().unwrap()),
        ("draft_version", token.as_str()),
    ];
    let form = c.get(FORM, S::OK).await;
    assert!(form.contains("/admin/posts/first-post/delete"));
    for hidden in ["/withdraw", "/discard", "/revisions"] {
        assert!(!form.contains(hidden));
    }
    c.submit(&format!("{dir}/delete"), &before, S::SEE_OTHER)
        .await;
    c.get(DRAFT, S::NOT_FOUND).await;
    let trash = c.data(TRASH).await;
    let id = &trash["items"][0]["id"];
    assert_eq!(trash["items"][0]["published"], false);
    let restore = format!("/ja/admin/trash/{id}/restore");
    c.submit(&restore, &[], S::SEE_OTHER).await;
    c.submit(&restore, &[], S::NOT_FOUND).await;
    c.submit(&format!("{dir}/delete"), &before, S::CONFLICT)
        .await;
    c.get(ARTICLE, S::NOT_FOUND).await;
    let recovered = c.data(DRAFT).await;
    assert_eq!(recovered["withdrawn"], true);
    let fields = [
        ("intent", "publish"),
        ("version", recovered["current_version"].as_str().unwrap()),
        ("draft_version", &recovered["version"].to_string()),
        ("title", "Later edition"),
        ("body", "After recovery"),
    ];
    c.submit(FORM, &fields, S::SEE_OTHER).await;
    assert_eq!(
        c.data(ARTICLE).await["published_at"],
        original["published_at"]
    );
    assert_eq!(c.data(ARTICLE).await["title"], "Later edition");
}

#[tokio::test]
async fn a_recovered_never_published_draft_stays_private_and_can_be_discarded() {
    let c = Client::installed_owner().await;
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"","body":"Private note"}),
        S::CREATED,
    )
    .await;
    let initial = c.data(DRAFT).await;
    let original = json!({"version":"","draft_version":initial["version"]});
    let id = remove(&c, &original, S::OK).await["data"]["id"].clone();
    let path = format!("/admin/trash/{id}/restore");
    c.post(POSTS, &article(), S::CREATED).await;
    let conflict = c.submit(&format!("/en{path}"), &[], S::CONFLICT).await;
    assert!(conflict.body.contains("still in Trash"));
    c.delete(ARTICLE).await;
    c.submit(&path, &[], S::SEE_OTHER).await;
    let draft = c.data(DRAFT).await;
    assert_eq!(draft["withdrawn"], false);
    assert_eq!(draft["body"], initial["body"]);
    assert!(draft["current_version"].is_null());
    remove(&c, &original, S::CONFLICT).await;
    c.get(ARTICLE, S::NOT_FOUND).await;
    c.request(
        Method::DELETE,
        DRAFT,
        Some(ORIGIN),
        Some(&json!({"version":draft["version"]})),
        S::OK,
    )
    .await;
    c.get(DRAFT, S::NOT_FOUND).await;
}

fn article() -> Value {
    json!({"slug":"first-post","title":"First edition","body":"\n**Original** & <sample>"})
}

async fn remove(client: &Client, input: &Value, status: S) -> Value {
    let response = client
        .request(Method::DELETE, ARTICLE, Some(ORIGIN), Some(input), status)
        .await;
    serde_json::from_str(&response.body).unwrap()
}

async fn assert_visibility(reader: &Client, published: bool, month: &str) {
    for path in [
        "/",
        "/en",
        "/ja/posts",
        "/zh_Hant/posts?category=field&tag=field",
        "/categories/field",
        "/tags/field",
        "/archive",
        "/rss.xml",
        "/rss.xml?category=field&tag=field&lang=ja",
        "/api/v1/archive",
        POSTS,
        "/sitemap.xml",
    ] {
        let body = reader.get(path, S::OK).await;
        assert_eq!(body.contains("first-post"), published, "{path}");
        assert!(!body.contains("Private note"), "{path}");
    }
    assert_eq!(
        reader.get("/sitemap.xml", S::OK).await.contains(month),
        published
    );
    for path in [CATEGORY, TAG] {
        assert_eq!(reader.data(path).await["count"], i64::from(published));
    }
    let expected = if published { S::OK } else { S::NOT_FOUND };
    for path in [
        month,
        ARTICLE,
        "/posts/first-post",
        "/en/posts/first-post",
        "/ja/posts/first-post",
        "/zh_Hant/posts/first-post",
    ] {
        let body = reader.get(path, expected).await;
        assert!(!body.contains("Private note"), "{path}");
    }
}

#[tokio::test]
async fn withdrawal_keeps_the_url_and_republishing_refreshes_every_public_view() {
    let client = Client::installed_owner().await;
    let reader = client.visitor();
    for path in [CATEGORIES, TAGS] {
        client
            .post(path, &json!({"slug":"field","name":"Field"}), S::CREATED)
            .await;
    }
    let mut input = article();
    input["category"] = json!("field");
    input["tags"] = json!(["field"]);
    client.post(POSTS, &input, S::CREATED).await;
    let original = client.data(ARTICLE).await;
    let date = original["published_at"].as_str().unwrap();
    let month = format!("/archive/{}/{}", &date[..4], &date[5..7]);
    assert_visibility(&reader, true, &month).await;
    let snapshot = json!({"version":client.data(EDIT).await["version"]});
    client.post(WITHDRAW, &snapshot, S::OK).await;
    assert_visibility(&reader, false, &month).await;
    client.get(EDIT, S::NOT_FOUND).await;
    client.get(REVISIONS, S::NOT_FOUND).await;
    client.put(ARTICLE, &article(), S::NOT_FOUND).await;
    client.post(POSTS, &input, S::CONFLICT).await;
    let draft = client.data(DRAFT).await;
    assert_eq!(draft["withdrawn"], true);
    assert_eq!(draft["body"], input["body"]);
    assert_eq!(draft["tags"], input["tags"]);
    assert_eq!(draft["category"], input["category"]);
    assert_ne!(snapshot["version"], draft["base_version"]);
    assert_eq!(draft["current_version"], draft["base_version"]);
    assert_eq!(
        client.data(DRAFTS).await["items"][0]["base_version"],
        draft["base_version"]
    );
    let token = json!({"version":draft["version"]});
    let refused = client
        .request(
            Method::DELETE,
            DRAFT,
            Some(ORIGIN),
            Some(&token),
            S::CONFLICT,
        )
        .await;
    assert!(refused.body.contains("POST_WITHDRAWN"));
    client.post(PUBLISH, &token, S::OK).await;
    assert_eq!(client.data(ARTICLE).await, original);
    assert_visibility(&reader, true, &month).await;
    client.post(WITHDRAW, &snapshot, S::CONFLICT).await;
    let live = client.data(EDIT).await;
    let id =
        remove(&client, &json!({"version":live["version"]}), S::OK).await["data"]["id"].clone();
    assert_visibility(&reader, false, &month).await;
    client
        .post(&format!("{TRASH}/{id}/restore"), &json!({}), S::OK)
        .await;
    assert_visibility(&reader, true, &month).await;
    assert_eq!(client.data(ARTICLE).await, original);
    remove(&client, &json!({"version":live["version"]}), S::CONFLICT).await;
}

#[tokio::test]
async fn trash_releases_the_slug_but_never_overwrites_its_new_owner_or_revives_old_forms() {
    let c = Client::installed_owner().await;
    c.post(POSTS, &article(), S::CREATED).await;
    let before = c.data(EDIT).await;
    c.delete(ARTICLE).await;
    let entry = c.data(TRASH).await["items"][0].clone();
    assert_eq!(entry["published"], true);
    assert_eq!(entry["has_draft"], false);
    assert!(entry.get("body").is_none());
    let action = format!("{TRASH}/{}/restore", entry["id"]);
    c.post(POSTS, &article(), S::CREATED).await;
    let stale = json!({"version":before["version"]});
    c.post(WITHDRAW, &stale, S::CONFLICT).await;
    remove(&c, &stale, S::CONFLICT).await;
    let conflict = c.post(&action, &json!({}), S::CONFLICT).await;
    assert!(conflict.body.contains("SLUG_TAKEN"));
    assert_eq!(c.data(TRASH).await["items"][0], entry);
    c.delete(ARTICLE).await;
    c.post(DRAFTS, &article(), S::CREATED).await;
    c.post(&action, &json!({}), S::CONFLICT).await;
    let draft = c.data(DRAFT).await;
    remove(
        &c,
        &json!({"version":"","draft_version":draft["version"]}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(TRASH).await["total"], 3);
    c.post(&action, &json!({}), S::OK).await;
    c.post(&action, &json!({}), S::NOT_FOUND).await;
    assert_eq!(c.data(TRASH).await["total"], 2);
    remove(&c, &stale, S::CONFLICT).await;
    assert_eq!(c.data(ARTICLE).await["title"], "First edition");
}

#[tokio::test]
async fn restoring_a_live_post_keeps_pending_edits_and_revision_ids_private() {
    let c = Client::installed_owner().await;
    c.post(POSTS, &article(), S::CREATED).await;
    c.put(
        ARTICLE,
        &json!({"title":"Second edition","body":"Revised"}),
        S::OK,
    )
    .await;
    let original = c.data(ARTICLE).await;
    let history = c.data(REVISIONS).await;
    let rev = format!("{REVISIONS}/{}", history["items"][0]["id"]);
    let base = c.data(EDIT).await["version"].clone();
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Private note","body":"Work","base_version":base}),
        S::CREATED,
    )
    .await;
    let token = c.data(DRAFT).await["version"].clone();
    remove(&c, &json!({"version":base}), S::CONFLICT).await;
    c.request(Method::DELETE, ARTICLE, Some(ORIGIN), None, S::CONFLICT)
        .await;
    let snapshot = json!({"version":base,"draft_version":token});
    let id = remove(&c, &snapshot, S::OK).await["data"]["id"].clone();
    for path in [ARTICLE, DRAFT, EDIT, REVISIONS, &rev] {
        c.get(path, S::NOT_FOUND).await;
    }
    assert_eq!(c.data(DRAFTS).await["total"], 0);
    assert_eq!(c.data(TRASH).await["items"][0]["has_draft"], true);
    c.post(&format!("{TRASH}/{id}/restore"), &json!({}), S::OK)
        .await;
    assert_eq!(c.data(ARTICLE).await, original);
    assert_eq!(c.data(REVISIONS).await, history);
    assert_eq!(c.data(&rev).await["title"], "First edition");
    let draft = c.data(DRAFT).await;
    assert_eq!(draft["title"], "Private note");
    assert_ne!(draft["version"], token);
    assert_eq!(draft["base_version"], draft["current_version"]);
    c.post(PUBLISH, &json!({"version":token}), S::CONFLICT)
        .await;
    c.post(
        &format!("{rev}/restore"),
        &json!({"version":base}),
        S::CONFLICT,
    )
    .await;
    assert!(
        !c.visitor()
            .get("/posts/first-post", S::OK)
            .await
            .contains("Private note")
    );
}

#[tokio::test]
async fn withdrawal_does_not_silently_accept_an_outdated_draft_base() {
    let c = Client::installed_owner().await;
    c.post(POSTS, &article(), S::CREATED).await;
    let base = c.data(EDIT).await["version"].clone();
    c.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Private note","body":"draft","base_version":base}),
        S::CREATED,
    )
    .await;
    let old = c.data(DRAFT).await["version"].clone();
    c.put(ARTICLE, &json!({"title":"Later","body":"Updated"}), S::OK)
        .await;
    let live = c.data(EDIT).await;
    c.post(WITHDRAW, &json!({"version":live["version"]}), S::CONFLICT)
        .await;
    c.post(
        WITHDRAW,
        &json!({"version":live["version"],"draft_version":live["draft_version"]}),
        S::OK,
    )
    .await;
    let draft = c.data(DRAFT).await;
    assert_ne!(draft["version"], old);
    assert_ne!(draft["current_version"], draft["base_version"]);
    assert_eq!(draft["body"], "draft");
    c.post(PUBLISH, &json!({"version":draft["version"]}), S::CONFLICT)
        .await;
    let form = c.get(FORM, S::OK).await;
    assert!(form.contains("name=\"reviewed_version\""));
    assert!(!form.contains("value=\"publish\""));
    let edit = json!({"title":"Reviewed","body":"combined","version":draft["version"],"base_version":draft["current_version"]});
    c.put(DRAFT, &edit, S::OK).await;
    c.get(ARTICLE, S::NOT_FOUND).await;
    let merged = c.data(DRAFT).await;
    c.post(PUBLISH, &json!({"version":merged["version"]}), S::OK)
        .await;
    assert_eq!(c.data(ARTICLE).await["body"], "combined");
    assert_eq!(c.data(REVISIONS).await["items"][0]["title"], "Later");
}
