use super::*;
use StatusCode as S;

const BASE: &str = "/api/admin/announcements";
const PUBLIC: &str = "/api/announcements";
const PAGE: &str = "/admin/interaction/announcements";

pub(super) fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}

pub(super) async fn permissions(base: &str, page: &str, payload: &Value) {
    let owner = Client::installed_owner().await;
    let (admin, _) = users::add(&owner, "opsadmin", "admin").await;
    let (editor, _) = users::add(&owner, "opswriter", "editor").await;
    let visitor = owner.visitor();
    let row = parse(&admin.post(base, payload, S::CREATED).await.body);
    let item = format!("{base}/{}", row["id"]);
    for (method, path) in [
        (Method::GET, base),
        (Method::POST, base),
        (Method::PUT, &item),
        (Method::PUT, &format!("{item}/toggle")),
        (Method::DELETE, &item),
    ] {
        for (client, status, code) in [
            (&visitor, S::UNAUTHORIZED, "UNAUTHORIZED"),
            (&editor, S::FORBIDDEN, "FORBIDDEN"),
        ] {
            let reply = client
                .request(method.clone(), path, Some(ORIGIN), Some(payload), status)
                .await;
            let error = parse(&reply.body);
            assert_eq!(error["success"], false);
            assert_eq!(error["error_code"], code);
        }
        if method != Method::GET {
            owner
                .request(
                    method,
                    path,
                    Some("https://other.invalid"),
                    Some(payload),
                    S::FORBIDDEN,
                )
                .await;
        }
    }
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let url = format!("{prefix}{page}");
        for (client, dest) in [(&visitor, "/login"), (&editor, "/account")] {
            let redirect = client
                .request(Method::GET, &url, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(
                redirect.headers[header::LOCATION],
                format!("{prefix}{dest}")
            );
        }
        let view = admin.request(Method::GET, &url, None, None, S::OK).await;
        assert!(view.body.contains(&format!("action=\"{url}\"")));
        assert!(view.body.contains(&format!("href=\"/ja{page}\"")));
        assert!(
            view.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
    }
    assert_eq!(parse(&admin.get(base, S::OK).await), json!([row]));
    let bad = parse(
        &admin
            .get(&format!("{base}?is_active=maybe"), S::UNPROCESSABLE_ENTITY)
            .await,
    );
    assert_eq!(bad["errors"][0]["field"], "query.is_active");
    for path in [format!("{base}/99999"), format!("{base}/99999/toggle")] {
        let err = parse(&admin.put(&path, &json!({}), S::NOT_FOUND).await.body);
        assert_eq!(err["error_code"], "NOT_FOUND");
        assert_eq!(err["success"], false);
    }
    let deleted = admin
        .request(Method::DELETE, &item, Some(ORIGIN), None, S::OK)
        .await;
    assert_eq!(parse(&deleted.body)["success"], true);
    admin
        .request(Method::DELETE, &item, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
}

#[tokio::test]
async fn announcements_require_staff_and_same_origin() {
    permissions(BASE, PAGE, &json!({"title":"News","content":"Sample"})).await;
}

#[tokio::test]
async fn public_announcements_apply_windows_order_and_changes_immediately() {
    let c = Client::installed_owner().await;
    let public = c.visitor();
    assert_eq!(parse(&public.get(PUBLIC, S::OK).await), json!([]));
    let mut ids = vec![];
    for (title, order, start, end, enabled) in [
        ("A", 2, None, None, true),
        ("B", 2, None, None, true),
        ("C", 1, Some("2001-01-01T08:00:00+08:00"), None, true),
        ("D", 0, None, None, false),
        ("E", 0, Some("2999-01-01T00:00"), None, true),
        ("F", 0, None, Some("2001-01-01T00:00:00Z"), true),
    ] {
        let input = json!({"title":title,"content":"Sample","sort_order":order,"start_time":start,"end_time":end,"is_active":enabled});
        let row = parse(&c.post(BASE, &input, S::CREATED).await.body);
        assert_eq!(row["is_dismissible"], true);
        assert_eq!(row["type"], "info");
        assert_eq!(row.as_object().unwrap().len(), 11);
        assert!(row["created_at"].as_str().unwrap().ends_with('Z'));
        ids.push(row["id"].as_i64().unwrap());
    }
    let rows = parse(
        &public
            .get(&format!("{PUBLIC}?is_active=false"), S::OK)
            .await,
    );
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| &r["title"])
            .collect::<Vec<_>>(),
        ["C", "B", "A"]
    );
    assert_eq!(rows[0]["start_time"], "2001-01-01T00:00:00.000000Z");
    for (filter, count) in [("", 6), ("?is_active=0", 1), ("?is_active=true", 5)] {
        assert_eq!(
            parse(&c.get(&format!("{BASE}{filter}"), S::OK).await)
                .as_array()
                .unwrap()
                .len(),
            count
        );
    }
    let item = format!("{BASE}/{}", ids[4]);
    let toggled = c
        .request(
            Method::PUT,
            &format!("{item}/toggle"),
            Some(ORIGIN),
            None,
            S::OK,
        )
        .await;
    assert_eq!(parse(&toggled.body)["is_active"], false);
    let input = json!({"start_time":null,"is_active":true,"is_dismissible":false,"type":"warning"});
    let changed = parse(&c.put(&item, &input, S::OK).await.body);
    assert_eq!(changed["title"], "E");
    assert_eq!(changed["start_time"], Value::Null);
    assert_eq!(changed["type"], "warning");
    assert_eq!(parse(&public.get(PUBLIC, S::OK).await)[0], changed);
    c.delete(&item).await;
    assert_eq!(parse(&public.get(PUBLIC, S::OK).await), rows);
}

#[tokio::test]
async fn bad_announcement_patch_cannot_partially_change_the_row() {
    let c = Client::installed_owner().await;
    let row = parse(
        &c.post(
            BASE,
            &json!({"title":"A","content":"字".repeat(2000),"start_time":"2020-01-01T00:00:00"}),
            S::CREATED,
        )
        .await
        .body,
    );
    let item = format!("{BASE}/{}", row["id"]);
    for bad in [
        json!({"title":"B","end_time":"2020-01-01T01:00:00+01:00"}),
        json!({"title":""}),
        json!({"title":"字".repeat(201)}),
        json!({"content":"a".repeat(2001)}),
        json!({"content":"<b>unsafe</b>"}),
        json!({"type":"alert"}),
        json!({"start_time":"yesterday"}),
        json!({"is_active":null}),
        json!({"sort_order":-1}),
        json!({"id":2}),
        json!({"revision":99}),
        json!({"metadata":"bad"}),
    ] {
        let err = parse(&c.put(&item, &bad, S::UNPROCESSABLE_ENTITY).await.body);
        assert_eq!(err["error_code"], "VALIDATION_ERROR");
        assert_eq!(err["success"], false);
    }
    assert_eq!(parse(&c.get(BASE, S::OK).await), json!([row]));
    let err = parse(
        &c.post(BASE, &json!({"content":"sample"}), S::UNPROCESSABLE_ENTITY)
            .await
            .body,
    );
    assert_eq!(err["errors"][0]["field"], "body.title");
}

#[tokio::test]
async fn announcement_forms_round_trip_with_api_and_escape_text() {
    let c = Client::installed_owner().await;
    let page = format!("/en{PAGE}");
    let input = [
        ("action", "save"),
        ("title", "A & B"),
        ("content", "Text"),
        ("type", "success"),
        ("is_active", "on"),
        ("sort_order", "1"),
        ("start_time", ""),
    ];
    let saved = c.submit(&page, &input, S::SEE_OTHER).await;
    assert_eq!(saved.headers[header::LOCATION], page);
    let rows = parse(&c.get(PUBLIC, S::OK).await);
    assert_eq!(rows[0]["is_dismissible"], false);
    let id = rows[0]["id"].to_string();
    let html = c.get(&page, S::OK).await;
    assert!(html.contains("A &amp; B") && html.contains("Announcements"));
    c.submit(
        &page,
        &[
            ("action", "save"),
            ("id", &id),
            ("title", "Updated"),
            ("is_active", "on"),
            ("is_dismissible", "on"),
        ],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(parse(&c.get(PUBLIC, S::OK).await)[0]["title"], "Updated");
    let bad = c
        .submit(
            &page,
            &[("action", "save"), ("id", &id), ("sort_order", "-2")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(bad.body.contains("Not saved"));
    c.submit(&page, &[("action", "toggle"), ("id", &id)], S::SEE_OTHER)
        .await;
    assert_eq!(parse(&c.get(PUBLIC, S::OK).await), json!([]));
    c.submit(&page, &[("action", "delete"), ("id", &id)], S::SEE_OTHER)
        .await;
    assert_eq!(parse(&c.get(BASE, S::OK).await), json!([]));
}

#[tokio::test]
async fn parallel_edits_merge_and_two_toggles_preserve_the_active_flag() {
    let c = Client::installed_owner().await;
    let row = parse(
        &c.post(BASE, &json!({"title":"A","content":"Sample"}), S::CREATED)
            .await
            .body,
    );
    let item = format!("{BASE}/{}", row["id"]);
    let title = json!({"title":"B"});
    let content = json!({"content":"Updated"});
    tokio::join!(c.put(&item, &title, S::OK), c.put(&item, &content, S::OK));
    let toggle = format!("{item}/toggle");
    let empty = json!({});
    tokio::join!(c.put(&toggle, &empty, S::OK), c.put(&toggle, &empty, S::OK));
    let rows = parse(&c.visitor().get(PUBLIC, S::OK).await);
    assert_eq!(rows[0]["title"], "B");
    assert_eq!(rows[0]["content"], "Updated");
}
