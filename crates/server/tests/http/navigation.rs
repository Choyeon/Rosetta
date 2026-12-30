use super::*;
use StatusCode as S;
use search_placeholders::{parse, permissions};

const BASE: &str = "/api/navigations";
const ALL: &str = "/api/admin/navigations";
const PAGE: &str = "/admin/system/navigation";

#[tokio::test]
async fn staff_and_origin_required() {
    permissions(
        BASE,
        ALL,
        PAGE,
        json!({"title":{"zh":"<script>bad</script>"},"url":"/"}),
    )
    .await;
}

#[tokio::test]
async fn hierarchy_visibility_location_and_invalid_paths() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    let top = parse(
        &c.post(
            BASE,
            &json!({"title":{"zh":"Root"},"url":"#","order":4}),
            S::CREATED,
        )
        .await
        .body,
    );
    let child = parse(
        &c.post(
            BASE,
            &json!({"title":{"zh":"Child"},"url":"/posts","parent_id":top["id"]}),
            S::CREATED,
        )
        .await
        .body,
    );
    let root = format!("{BASE}/{}", top["id"]);
    let sub = format!("{BASE}/{}", child["id"]);
    for bad in [
        json!({"url":"//invalid.test"}),
        json!({"url":"javascript:bad"}),
        json!({"url":"/\\invalid.test"}),
        json!({"location":"unknown"}),
        json!({"parent_id":child["id"]}),
        json!({"parent_id":500}),
    ] {
        c.request(
            Method::PUT,
            &root,
            Some(ORIGIN),
            Some(&bad),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert_eq!(parse(&guest.get(BASE, S::OK).await), json!([child, top]));
    c.request(
        Method::PUT,
        &sub,
        Some(ORIGIN),
        Some(&json!({"is_active":false,"parent_id":null})),
        S::OK,
    )
    .await;
    assert_eq!(parse(&guest.get(BASE, S::OK).await), json!([top]));
    assert!(parse(&c.get(ALL, S::OK).await)[0]["parent_id"].is_null());
    c.request(
        Method::PUT,
        &sub,
        Some(ORIGIN),
        Some(&json!({"parent_id":top["id"]})),
        S::OK,
    )
    .await;
    let path = format!("/ja{PAGE}");
    c.submit(
        &path,
        &[
            ("action", "save"),
            ("title.ja", "A & B"),
            ("url", "https://example.invalid/menu"),
            ("location", "footer"),
            ("order", "1"),
            ("target_blank", "on"),
            ("is_active", "on"),
        ],
        S::SEE_OTHER,
    )
    .await;
    let footer = parse(&guest.get(&format!("{BASE}?location=footer"), S::OK).await);
    assert_eq!(footer[0]["target_blank"], true);
    assert!(c.get(&path, S::OK).await.contains("A &amp; B"));
    assert_eq!(
        parse(&c.get(&format!("{ALL}?location=header"), S::OK).await)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    c.submit(
        &path,
        &[("action", "delete"), ("id", &top["id"].to_string())],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(parse(&c.get(ALL, S::OK).await), footer);
}
