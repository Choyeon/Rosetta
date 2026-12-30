use super::*;
use StatusCode as S;
use search_placeholders::{parse, permissions};

const BASE: &str = "/api/friend-links";
const ALL: &str = "/api/admin/friend-links";
const PAGE: &str = "/admin/system/friendlinks";
const APPLY: &str = "/api/friend-links/apply";

async fn enable(c: &Client, captcha: bool) {
    c.request(
        Method::PATCH,
        "/api/settings/features",
        Some(ORIGIN),
        Some(&json!({"enable_friend_apply":true,"enable_captcha":captcha})),
        S::OK,
    )
    .await;
}

#[tokio::test]
async fn staff_and_origin_required() {
    permissions(
        BASE,
        ALL,
        PAGE,
        json!({"name":"<script>bad</script>","url":"https://example.invalid"}),
    )
    .await;
}

#[tokio::test]
async fn application_receipts_and_moderation() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    let data = json!({"url":"https://link.invalid/test","name":"Site & notes","description":"pending-only"});
    assert_eq!(
        parse(&guest.post(APPLY, &data, S::FORBIDDEN).await.body)["error_code"],
        "FRIEND_APPLY_DISABLED"
    );
    enable(&c, false).await;
    for wrong in [
        json!({"status":"approved"}),
        json!({"name":"<a>"}),
        json!({"logo":"/relative"}),
        json!({"url":"javascript:bad"}),
    ] {
        let mut payload = data.clone();
        payload
            .as_object_mut()
            .unwrap()
            .extend(wrong.as_object().unwrap().clone());
        guest.post(APPLY, &payload, S::UNPROCESSABLE_ENTITY).await;
    }
    let receipt = parse(&guest.post(APPLY, &data, S::CREATED).await.body);
    assert_eq!(receipt["status"], "pending");
    assert_eq!(receipt["duplicate"], false);
    assert_eq!(receipt.as_object().unwrap().len(), 4);
    let repeat = parse(&guest.post(APPLY, &data, S::OK).await.body);
    assert_eq!(repeat["duplicate"], true);
    assert_eq!(repeat["id"], receipt["id"]);
    assert_eq!(
        parse(&c.get(&format!("{BASE}?all=true"), S::OK).await),
        json!([])
    );
    assert!(
        !guest
            .get("/api/settings/public", S::OK)
            .await
            .contains("pending-only")
    );
    let private = parse(&c.get(ALL, S::OK).await);
    assert_eq!(private.as_array().unwrap().len(), 1);
    assert_eq!(private[0]["name"], json!({"zh":"Site & notes"}));
    assert_eq!(private[0]["is_active"], false);
    let path = format!("{BASE}/{}", receipt["id"]);
    c.request(
        Method::PUT,
        &path,
        Some(ORIGIN),
        Some(&json!({"status":"rejected","is_active":true})),
        S::OK,
    )
    .await;
    let next = parse(&guest.post(APPLY, &data, S::CREATED).await.body);
    assert_ne!(next["id"], receipt["id"]);
    let id = next["id"].to_string();
    let page = format!("/zh_Hant{PAGE}");
    assert!(c.get(&page, S::OK).await.contains("Site &amp; notes"));
    c.submit(
        &page,
        &[
            ("action", "save"),
            ("id", &id),
            ("status", "approved"),
            ("target_blank", "on"),
        ],
        S::SEE_OTHER,
    )
    .await;
    let visible = parse(&guest.get(BASE, S::OK).await);
    assert_eq!(visible.as_array().unwrap().len(), 1);
    assert_eq!(visible[0]["is_active"], true);
    assert_eq!(visible[0]["target_blank"], true);
    assert_eq!(
        parse(&guest.post(APPLY, &data, S::OK).await.body)["status"],
        "approved"
    );
    c.submit(&page, &[("action", "delete"), ("id", &id)], S::SEE_OTHER)
        .await;
    assert_eq!(parse(&guest.get(BASE, S::OK).await), json!([]));
}

#[tokio::test]
async fn captcha_gate_and_request_window() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    enable(&c, true).await;
    let data = json!({"name":"Example","url":"https://one.invalid/"});
    assert_eq!(
        parse(&guest.post(APPLY, &data, S::BAD_REQUEST).await.body)["error_code"],
        "CAPTCHA_REQUIRED"
    );
    assert_eq!(parse(&c.get(ALL, S::OK).await), json!([]));
    let expired = json!({"name":"Example","url":"https://one.invalid/","captcha_key":"missing","captcha_code":"1111"});
    assert_eq!(
        parse(&guest.post(APPLY, &expired, S::BAD_REQUEST).await.body)["error_code"],
        "CAPTCHA_EXPIRED"
    );
    c.post(APPLY, &data, S::CREATED).await;
    enable(&c, false).await;
    for _ in 3..10 {
        guest.post(APPLY, &data, S::OK).await;
    }
    let reply = guest.post(APPLY, &data, S::TOO_MANY_REQUESTS).await;
    assert!(reply.headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn string_fields_and_legacy_active_flag() {
    let c = Client::installed_owner().await;
    let made=parse(&c.post(BASE,&json!({"name":"abc","description":"test","url":"https://two.invalid","is_active":true}),S::CREATED).await.body);
    assert_eq!(made["status"], "approved");
    assert_eq!(made["name"], json!({"en":"abc","zh":"abc"}));
    let path = format!("{BASE}/{}", made["id"]);
    let edited = c
        .request(
            Method::PUT,
            &path,
            Some(ORIGIN),
            Some(&json!({"description":null,"is_active":false})),
            S::OK,
        )
        .await;
    assert_eq!(parse(&edited.body)["status"], "pending");
    assert!(parse(&edited.body)["description"].is_null());
    assert_eq!(parse(&c.get(BASE, S::OK).await), json!([]));
}
