use super::*;
use StatusCode as S;

const BASE: &str = "/api/search-placeholders";
const ALL: &str = "/api/search-placeholders/all";
const PAGE: &str = "/admin/system/search-placeholders";

#[tokio::test]
async fn independent_edits_survive_router_restart_and_ids_are_not_reused() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let owner = Client::install_on(db.clone()).await;
    let data = json!({"text":{"zh":"first"}});
    let first = parse(&owner.post(BASE, &data, S::CREATED).await.body);
    let item = format!("{BASE}/{}", first["id"]);
    let order = json!({"order":8});
    let disable = json!({"is_active":false});
    tokio::join!(
        owner.request(Method::PUT, &item, Some(ORIGIN), Some(&order), S::OK),
        owner.request(Method::PUT, &item, Some(ORIGIN), Some(&disable), S::OK)
    );
    let saved = parse(&owner.get(ALL, S::OK).await);
    assert_eq!(saved[0]["order"], 8);
    assert_eq!(saved[0]["is_active"], false);
    owner
        .request(Method::DELETE, &item, Some(ORIGIN), None, S::OK)
        .await;
    let second = parse(&owner.post(BASE, &data, S::CREATED).await.body);
    assert_ne!(first["id"], second["id"]);
    let restarted = Client {
        app: rosetta::app(db, ORIGIN).await.unwrap(),
        cookie: None,
    };
    assert_eq!(parse(&restarted.get(BASE, S::OK).await), json!(["first"]));
}

pub(super) fn parse(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}

pub(super) async fn permissions(base: &str, all: &str, page: &str, payload: Value) {
    let owner = Client::installed_owner().await;
    let (admin, _) = users::add(&owner, "siteadmin", "admin").await;
    let (editor, _) = users::add(&owner, "siteeditor", "editor").await;
    let visitor = owner.visitor();
    let row = parse(&admin.post(base, &payload, S::CREATED).await.body);
    let item = format!("{base}/{}", row["id"]);
    for (method, path) in [
        (Method::GET, all),
        (Method::POST, base),
        (Method::PUT, &item),
        (Method::DELETE, &item),
    ] {
        for (who, expected, code) in [
            (&visitor, S::UNAUTHORIZED, "UNAUTHORIZED"),
            (&editor, S::FORBIDDEN, "FORBIDDEN"),
        ] {
            let reply = who
                .request(method.clone(), path, Some(ORIGIN), Some(&payload), expected)
                .await;
            let err = parse(&reply.body);
            assert_eq!(err["error_code"], code);
            assert_eq!(err["success"], false);
        }
        if method != Method::GET {
            admin
                .request(
                    method,
                    path,
                    Some("https://other.invalid"),
                    Some(&payload),
                    S::FORBIDDEN,
                )
                .await;
        }
    }
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}{page}");
        for (client, dest) in [(&visitor, "/login"), (&editor, "/account")] {
            let r = client
                .request(Method::GET, &path, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(r.headers[header::LOCATION], format!("{prefix}{dest}"));
        }
        let body = admin.get(&path, S::OK).await;
        assert!(body.contains(&format!("action=\"{path}\"")));
        assert!(!body.contains("<script>bad"));
        for lang in ["zh", "en", "ja", "zh_Hant"] {
            assert!(body.contains(&format!(".{lang}\"")));
        }
    }
    let r = admin
        .request(Method::DELETE, &item, Some(ORIGIN), None, S::OK)
        .await;
    assert_eq!(parse(&r.body)["success"], true);
    let r = admin
        .request(Method::DELETE, &item, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
    assert_eq!(parse(&r.body)["error_code"], "NOT_FOUND");
}

#[tokio::test]
async fn staff_and_origin_required() {
    permissions(
        BASE,
        ALL,
        PAGE,
        json!({"text":{"zh":"<script>bad</script>"}}),
    )
    .await;
}

#[tokio::test]
async fn fallback_order_active_and_partial_updates() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    for data in [
        json!({"text":{"zh":" 中文 ","ja":"日本語","zh_Hant":"繁體","en":"  "},"order":2}),
        json!({"text":{"en":"first"}}),
        json!({"text":{"en":"last"},"order":2}),
        json!({"text":{"zh":"private"},"is_active":false}),
    ] {
        c.post(BASE, &data, S::CREATED).await;
    }
    for (lang, label) in [
        ("zh", "中文"),
        ("ja", "日本語"),
        ("zh_Hant", "繁體"),
        ("en", "中文"),
    ] {
        assert_eq!(
            parse(&guest.get(&format!("{BASE}?lang={lang}"), S::OK).await),
            json!(["first", label, "last"])
        );
    }
    let rows = parse(&c.get(ALL, S::OK).await);
    assert_eq!(rows.as_array().unwrap().len(), 4);
    assert!(rows[2]["text"].get("en").is_none());
    let path = format!("{BASE}/{}", rows[2]["id"]);
    for bad in [
        json!({"order":-1}),
        json!({"text":{"zh":" "},"order":7}),
        json!({"id":1}),
    ] {
        let r = c
            .request(
                Method::PUT,
                &path,
                Some(ORIGIN),
                Some(&bad),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        assert_eq!(parse(&r.body)["success"], false);
    }
    let r = c
        .request(
            Method::PUT,
            &path,
            Some(ORIGIN),
            Some(&json!({"is_active":false})),
            S::OK,
        )
        .await;
    assert_eq!(parse(&r.body)["order"], 2);
    assert_eq!(
        parse(&guest.get(BASE, S::OK).await),
        json!(["first", "last"])
    );
}

#[tokio::test]
async fn native_form_escapes_edits_and_deletes() {
    let c = Client::installed_owner().await;
    let url = format!("/en{PAGE}");
    c.submit(
        &url,
        &[
            ("action", "save"),
            ("text.zh", "<script>bad</script>"),
            ("is_active", "on"),
            ("order", "1"),
        ],
        S::SEE_OTHER,
    )
    .await;
    let html = c.get(&url, S::OK).await;
    assert!(html.contains("&lt;script&gt;") && !html.contains("<script>bad"));
    let id = parse(&c.get(ALL, S::OK).await)[0]["id"].to_string();
    c.submit(
        &url,
        &[
            ("action", "save"),
            ("id", &id),
            ("text.en", "updated"),
            ("is_active", "on"),
        ],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(parse(&c.get(BASE, S::OK).await), json!(["updated"]));
    c.submit(
        &url,
        &[("action", "save"), ("text.en", " ")],
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    c.submit(&url, &[("action", "delete"), ("id", &id)], S::SEE_OTHER)
        .await;
    assert_eq!(parse(&c.get(ALL, S::OK).await), json!([]));
}
