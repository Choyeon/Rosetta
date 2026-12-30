use super::*;
use rosetta_database::{Kind, Term};

const OLD: &str = "/api/blog/users/me/history";
const NEW: &str = "/api/v1/users/me/history";
const VIEW: &str = "/api/blog/posts/1/view";
const REPORT: &str = "/api/v1/posts/hot/view";

pub(super) async fn call(c: &Client, method: Method, path: &str, expected: S) -> Value {
    let reply = c.request(method, path, Some(ORIGIN), None, expected).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    value(reply)
}

#[tokio::test]
async fn only_the_current_reader_can_record_list_or_clear() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    assert!(db.publish("hot", "Hot", "Article body").await?);
    for (method, path) in [
        (Method::POST, VIEW),
        (Method::POST, REPORT),
        (Method::DELETE, OLD),
        (Method::DELETE, NEW),
    ] {
        call(&guest, method.clone(), path, S::UNAUTHORIZED).await;
        owner.request(method, path, None, None, S::FORBIDDEN).await;
    }
    for path in [OLD, NEW] {
        assert_eq!(
            call(&guest, Method::GET, path, S::UNAUTHORIZED).await["error_code"],
            "LOGIN_REQUIRED"
        );
    }
    let empty = json!({"page":1,"page_size":20,"total":0,"total_pages":0,"items":[]});
    assert_eq!(call(&reader, Method::GET, OLD, S::OK).await, empty);
    assert_eq!(reader.data(NEW).await, empty);
    let reply = call(&reader, Method::POST, VIEW, S::OK).await;
    assert_eq!(
        reply,
        json!({"success":true,"liked":false,"likes_count":0,"message":"已记录"})
    );
    let initial = reader.data(NEW).await;
    assert_eq!(initial["items"][0]["post"]["views"], 0);
    assert_eq!(owner.data(&format!("{NEW}?user_id=2")).await, empty);
    assert_eq!(
        call(&reader, Method::POST, REPORT, S::OK).await["data"]["recorded"],
        true
    );
    let updated = call(&reader, Method::GET, &format!("{OLD}?user_id=1"), S::OK).await;
    assert_eq!(updated["total"], 1);
    assert_eq!(initial["items"][0]["id"], updated["items"][0]["id"]);
    assert_ne!(
        initial["items"][0]["viewed_at"],
        updated["items"][0]["viewed_at"]
    );
    call(&owner, Method::POST, VIEW, S::OK).await;
    call(&owner, Method::DELETE, &format!("{NEW}?user_id=2"), S::OK).await;
    assert_eq!(owner.data(NEW).await, empty);
    assert_eq!(reader.data(NEW).await, updated);
    assert_eq!(
        call(&reader, Method::DELETE, OLD, S::OK).await["success"],
        true
    );
    assert_eq!(reader.data(NEW).await, empty);
    patch(&owner, 2, json!({"version":1,"is_banned":true}), S::OK).await;
    call(&reader, Method::GET, NEW, S::UNAUTHORIZED).await;
    call(&reader, Method::POST, VIEW, S::UNAUTHORIZED).await;
    Ok(())
}

#[tokio::test]
async fn numeric_ids_slugs_validation_and_out_of_range_pages() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    assert!(db.publish("id", "First", "Text").await?);
    assert!(db.publish("1", "Second", "Text").await?);
    for raw in ["id", "nope", "1.1", "1__0", "9223372036854775808", "%FF"] {
        let path = format!("/api/blog/posts/{raw}/view");
        let bad = call(&c, Method::POST, &path, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(bad["error_code"], "VALIDATION_ERROR");
        assert_eq!(bad["errors"][0]["field"], "path.post_id");
    }
    for raw in ["0", "-1", "3"] {
        call(
            &c,
            Method::POST,
            &format!("/api/blog/posts/{raw}/view"),
            S::NOT_FOUND,
        )
        .await;
    }
    call(
        &c,
        Method::GET,
        "/api/blog/posts/id/view",
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    call(&c, Method::POST, "/api/blog/posts/+0_1.00/view", S::OK).await;
    call(&c, Method::POST, "/api/v1/posts/1/view", S::OK).await;
    for (path, code) in [(OLD, "VALIDATION_ERROR"), (NEW, "VALIDATION_FAILED")] {
        let invalid = call(
            &c,
            Method::GET,
            &format!("{path}?page=a&page_size=101"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(invalid["error_code"], code);
        assert_eq!(invalid["errors"][0]["field"], "query.page");
        assert_eq!(invalid["errors"][1]["field"], "query.page_size");
        for (page, slug) in [(1, "1"), (2, "id")] {
            let result = call(
                &c,
                Method::GET,
                &format!("{path}?page=0&page={page}&page_size=0&page_size=1"),
                S::OK,
            )
            .await;
            let result = result.get("data").unwrap_or(&result);
            assert_eq!(result["total_pages"], 2);
            assert_eq!(result["items"][0]["post"]["slug"], slug);
        }
    }
    let page = c.data(&format!("{NEW}?page=9223372036854775807")).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"], json!([]));
    assert!(db.withdraw("id", "base", None).await?);
    call(&c, Method::POST, VIEW, S::NOT_FOUND).await;
    assert_eq!(c.data(NEW).await["total"], 1);
    Ok(())
}

async fn report(c: &Client, stamp: &str, expected: S) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(REPORT)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, c.cookie.as_ref().unwrap())
        .header("x-rosetta-edition", stamp)
        .body(Body::empty())
        .unwrap();
    assert_eq!(c.app.clone().oneshot(req).await.unwrap().status(), expected);
}

#[tokio::test]
async fn a_delayed_report_cannot_cross_readers_or_article_lifetimes() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let (other, _) = add(&c, "reader", "subscriber").await;
    let guest = c.visitor();
    assert!(db.publish("hot", "Title", "Text").await?);
    let path = "/posts/slug/hot";
    let plain = guest.get(path, S::OK).await;
    assert!(!plain.contains("data-edition") && !plain.contains("<script"));
    let signed = c.get(path, S::OK).await;
    assert!(signed.contains("data-view=\"hot\""));
    let stamp = signed
        .split_once("data-edition=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    assert_eq!(guest.get(path, S::OK).await, plain);
    assert_eq!(c.data(NEW).await["total"], 0);
    report(&c, stamp, S::OK).await;
    report(&other, stamp, S::CONFLICT).await;
    assert_eq!(other.data(NEW).await["total"], 0);
    assert_eq!(c.data(NEW).await["items"][0]["post"]["views"], 3);
    let id = db.trash_post("hot", None).await?.unwrap();
    report(&c, stamp, S::NOT_FOUND).await;
    assert!(db.publish("hot", "Title", "Text").await?);
    report(&c, stamp, S::CONFLICT).await;
    assert_eq!(c.data(NEW).await["total"], 0);
    assert!(db.purge_trash(id).await?);
    Ok(())
}

#[tokio::test]
async fn four_languages_show_only_the_visible_card_and_link_to_the_article() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let term = Term {
        slug: "field".into(),
        name: "田野".into(),
        name_en: "Field".into(),
        name_ja: "野原".into(),
        name_zh_hant: "田園".into(),
    };
    assert!(db.create_term(Kind::Category, &term).await?);
    assert!(
        db.publish_with_terms("hot", "<em>Note</em>", "BodyOnly", Some("field"), None)
            .await?
    );
    call(&c, Method::POST, VIEW, S::OK).await;
    for (prefix, lang, title, category) in [
        ("", "zh", "阅读历史", "田野"),
        ("/en", "en", "Reading history", "Field"),
        ("/ja", "ja", "閲覧履歴", "野原"),
        ("/zh_Hant", "zh_Hant", "閱讀歷史", "田園"),
    ] {
        let url = format!("{prefix}/account/history");
        assert!(
            c.get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&url)
        );
        let out = c
            .visitor()
            .request(Method::GET, &url, None, None, S::SEE_OTHER)
            .await;
        assert_eq!(out.headers[header::LOCATION], format!("{prefix}/login"));
        let html = c.get(&url, S::OK).await;
        assert!(html.contains("noindex, follow") && html.contains(title));
        assert!(html.contains(category) && html.contains("&lt;em&gt;Note&lt;/em&gt;"));
        assert!(html.contains(&format!("href=\"{prefix}/posts/slug/hot\"")));
        assert!(!html.contains("BodyOnly"));
        let result = call(&c, Method::GET, &format!("{OLD}?lang={lang}"), S::OK).await;
        assert_eq!(result["items"][0]["post"]["category"]["name"], category);
        for key in [
            "BodyOnly",
            "user_id",
            "generation",
            "author",
            "email",
            "session_version",
        ] {
            assert!(!result.to_string().contains(key));
        }
    }
    Ok(())
}
