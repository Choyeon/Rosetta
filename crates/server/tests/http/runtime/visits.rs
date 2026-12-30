use super::*;
use StatusCode as S;
use axum::Extension;
use rosetta::monitoring::{Pageview, SyntheticVisits};
use std::sync::Arc;
use time::{Duration, OffsetDateTime};

const API: &str = "/api/monitoring/visits";
const EDGE: &str = "/api/monitoring/pageviews";
const PAGE: &str = "/admin/tools/visits";

fn event(path: &str) -> Value {
    json!({"path":path,"method":"get","ip":" 192.0.2.8 ","status_code":201,"response_time_ms":27,
        "cookie_names":"lang=discarded; sid=never-store; lang; ; third=never-store","accept_language":"ja",
        "referer":"https://ref.invalid/<mark>","user_agent":"Mozilla/5.0 (Windows NT 10.0) Chrome/112.0 Edg/112.1"})
}

async fn emit(c: &Client, keys: &[&str], origin: &str, data: &Value, expected: S) -> Value {
    let mut r = Request::post(EDGE)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", "203.0.113.88");
    for key in keys {
        r = r.header("x-rosetta-purge-secret", *key);
    }
    let response = c
        .app
        .clone()
        .oneshot(r.body(Body::from(data.to_string())).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), expected);
    assert!(
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn fetch(c: &Client, query: &str) -> Value {
    serde_json::from_str(&c.get(&format!("{API}{query}"), S::OK).await).unwrap()
}

#[tokio::test]
async fn opt_in_report_enforces_origin_key_schema_queue_capacity_and_cookie_privacy() {
    let mut owner = Client::installed_owner().await;
    let payload = event("/article");
    let secret = format!("synthetic-{:032x}", rand::random::<u128>());
    let keys = [secret.as_str()];
    emit(&owner, &keys, ORIGIN, &payload, S::FORBIDDEN).await;
    let mut disabled = owner.visitor();
    disabled.app = disabled.app.layer(Extension(Arc::new(
        SyntheticVisits::new(0, 1)
            .with_reporting("   ")
            .await
            .unwrap(),
    )));
    emit(&disabled, &keys, ORIGIN, &payload, S::FORBIDDEN).await;
    let original = owner.app.clone();
    let source = SyntheticVisits::new(7, 1)
        .with_reporting(&secret)
        .await
        .unwrap();
    owner.app = owner.app.layer(Extension(Arc::new(source)));
    let guest = owner.visitor();
    emit(&guest, &[], ORIGIN, &payload, S::FORBIDDEN).await;
    emit(&guest, &["wrong"], ORIGIN, &payload, S::FORBIDDEN).await;
    emit(&guest, &[&secret, &secret], ORIGIN, &payload, S::FORBIDDEN).await;
    emit(
        &guest,
        &keys,
        "http://127.0.0.1:8188",
        &payload,
        S::FORBIDDEN,
    )
    .await;
    for (field, value) in [
        ("extra", json!(true)),
        ("user_id", json!(5)),
        ("path", json!("")),
        ("status_code", json!(600)),
        ("response_time_ms", json!(3_600_001)),
        ("cookie_names", json!("x".repeat(256))),
        ("user_agent", json!("a".repeat(501))),
    ] {
        let mut invalid = payload.clone();
        invalid[field] = value;
        emit(&guest, &keys, ORIGIN, &invalid, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(
        emit(&guest, &keys, ORIGIN, &payload, S::ACCEPTED).await,
        json!({"recorded":true})
    );
    guest.get(API, S::UNAUTHORIZED).await;
    assert_eq!(
        emit(&guest, &keys, ORIGIN, &event("/dropped"), S::ACCEPTED).await,
        json!({"recorded":false})
    );
    let result = fetch(&owner, "").await;
    assert_eq!(result["total"], 1);
    assert_eq!(result["synthetic"], true);
    let row = &result["items"][0];
    assert_eq!(row["path"], "/article");
    assert_eq!(row["method"], "GET");
    assert_eq!(row["ip"], "192.0.2.8");
    assert_eq!(row["cookie_names"], "lang; sid; third");
    assert_eq!(row["browser"], "Edge");
    assert_eq!(row["browser_version"], "112.1");
    assert_eq!(row["os_version"], "10 / 11");
    assert_eq!(row["device"], "desktop");
    assert_eq!(row["is_bot"], false);
    assert!(row["user_id"].is_null() && row["username"].is_null());
    let html = owner.get(PAGE, S::OK).await;
    for private in ["never-store", "discarded", "203.0.113.88", &secret] {
        assert!(!result.to_string().contains(private) && !html.contains(private));
    }
    assert!(html.contains("lang; sid; third") && !html.contains("<mark>"));
    let bot = json!({"path":"/bot","user_agent":"Googlebot-Image/1.0","ip":"unknown","status_code":404,"response_time_ms":0});
    assert_eq!(
        emit(&guest, &keys, ORIGIN, &bot, S::ACCEPTED).await["recorded"],
        true
    );
    let bots = fetch(&owner, "?kind=bot").await;
    assert_eq!(bots["total"], 1);
    assert_eq!(bots["items"][0]["bot_name"], "Googlebot-Image");
    assert!(bots["items"][0]["ip"].is_null());
    assert_eq!(bots["unique_ips"], 1);
    assert_eq!(fetch(&owner, "/summary").await["total"], 2);
    owner.app = original;
    owner.get(API, S::NOT_FOUND).await;
    owner.get(PAGE, S::NOT_FOUND).await;
}

fn history() -> SyntheticVisits {
    let mut source = SyntheticVisits::new(10, 2);
    let now = OffsetDateTime::now_utc();
    for i in 0..13 {
        let mut data = event("/posts/100%_x&<b>");
        data["ip"] = json!(format!("192.0.2.{}", i % 3));
        data["user_agent"] =
            json!("Mozilla/5.0 (iPad; CPU OS 17_2 like Mac OS X) Version/17.1 Mobile Safari/605.1");
        if i == 0 {
            data["user_agent"] = json!("Bingbot/1.0");
        }
        let bot = match i {
            0 => Some(true),
            1 => None,
            _ => Some(false),
        };
        assert!(source.seed(
            serde_json::from_value(data).unwrap(),
            now,
            bot,
            Some((25, "<example>".into()))
        ));
    }
    for (path, days) in [("/posts/100ZZx", 2), ("/older", 8), ("/expired", 11)] {
        let data: Pageview = serde_json::from_value(event(path)).unwrap();
        assert!(source.seed(data, now - Duration::days(days), Some(false), None));
    }
    source
}

#[tokio::test]
async fn visits_filter_before_kind_literal_search_pagination_time_and_retention() {
    let mut owner = Client::installed_owner().await;
    owner.app = owner.app.layer(Extension(Arc::new(history())));
    let all = fetch(&owner, "").await;
    assert_eq!(all["total"], 14);
    assert_eq!(all["page_size"], 50);
    assert_eq!(all["items"][0]["id"], 13);
    assert_eq!(all["items"][0]["os"], "iPadOS");
    assert_eq!(all["items"][0]["os_version"], "17.2");
    assert_eq!(all["items"][0]["device"], "tablet");
    assert_eq!(all["items"][0]["user_id"], 25);
    assert_eq!(all["items"][0]["username"], "<example>");
    assert_eq!(all["items"][11]["is_bot"], Value::Null);
    let page = fetch(
        &owner,
        "?kind=human&path=%25_x&status=201&page_size=10&page=2",
    )
    .await;
    assert_eq!(page["total"], 11);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], 3);
    assert_eq!(page["unique_ips"], 3);
    assert_eq!(page["bot_total"], 1);
    assert_eq!(page["data_since"], all["data_since"]);
    assert_eq!(fetch(&owner, "?ip=2.1&path=_").await["total"], 4);
    assert_eq!(fetch(&owner, "?ip=%25").await["total"], 0);
    assert_eq!(fetch(&owner, "?status=404").await["total"], 0);
    assert_eq!(fetch(&owner, "?days=1").await["total"], 13);
    assert_eq!(
        fetch(&owner, "?page=18446744073709551615").await["items"],
        json!([])
    );
    let more = fetch(&owner, "?days=365").await;
    assert_eq!(more["window_truncated"], true);
    assert_eq!(more["total"], 15);
    assert_eq!(more["retention_days"], 10);
    assert!(!more.to_string().contains("/expired"));
    let summary = fetch(&owner, "/summary").await;
    assert_eq!(summary["total"], 15);
    assert_eq!(summary["trend"].as_array().unwrap().len(), 7);
    assert_eq!(summary["data_since"], more["data_since"]);
    for query in [
        "days=0",
        "days=366",
        "page=0",
        "page_size=9",
        "page_size=201",
        "kind=other",
        "status=99",
        "status=600",
        "status=abc",
        &format!("ip={}", "a".repeat(65)),
        &format!("path={}", "a".repeat(201)),
    ] {
        owner
            .get(&format!("{API}?{query}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
}

#[tokio::test]
async fn visits_staff_pages_have_safe_details_localized_navigation_and_matching_controls() {
    let mut owner = Client::installed_owner().await;
    owner.app = owner.app.layer(Extension(Arc::new(history())));
    let (editor, _) = users::add(&owner, "visitviewer", "editor").await;
    editor.get(API, S::FORBIDDEN).await;
    owner.visitor().get(API, S::UNAUTHORIZED).await;
    for (prefix, title) in [
        ("", "访客记录"),
        ("/en", "Visitor records"),
        ("/ja", "訪問記録"),
        ("/zh_Hant", "訪客記錄"),
    ] {
        let path = format!("{prefix}{PAGE}");
        for (visitor, target) in [(&owner.visitor(), "/login"), (&editor, "/account")] {
            let redirect = visitor
                .request(Method::GET, &path, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(
                redirect.headers[header::LOCATION],
                format!("{prefix}{target}")
            );
        }
        let dash = owner
            .get(&format!("{prefix}/admin/tools/monitoring"), S::OK)
            .await;
        assert!(dash.contains(&format!("href=\"{path}\"")));
        let response = owner
            .request(
                Method::GET,
                &format!("{path}?kind=human&path=%25_x%26&status=201&page_size=10"),
                None,
                None,
                S::OK,
            )
            .await;
        assert!(
            response.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        let html = response.body;
        for needle in [
            title,
            "noindex, follow",
            "<details",
            "<summary",
            "rel=\"next\"",
            "page=2",
            "path=%25%5Fx%26",
            "&lt;example&gt;",
            "lang; sid; third",
            &format!("action=\"{path}\""),
            &format!("{prefix}/admin/tools/monitoring"),
        ] {
            assert!(html.contains(needle), "missing {needle} for {path}");
        }
        assert!(!html.contains("<b>") && !html.contains("never-store"));
        let next = owner
            .get(
                &format!("{path}?page=2&page_size=10&kind=human&path=%25_x%26"),
                S::OK,
            )
            .await;
        assert!(next.contains("rel=\"prev\"") && !next.contains("rel=\"next\""));
    }
    assert!(
        owner
            .get("/en/admin/tools/visits?status=404", S::OK)
            .await
            .contains("No matching visits")
    );
}
