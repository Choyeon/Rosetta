use super::announcements::{parse, permissions};
use super::*;
use StatusCode as S;

const BASE: &str = "/api/admin/hero/slides";
const PUBLIC: &str = "/api/hero/slides";
const PAGE: &str = "/admin/content/hero";

#[tokio::test]
async fn hero_pages_and_management_require_staff_and_same_origin() {
    permissions(BASE, PAGE, &json!({"media_url":"/synthetic.jpg"})).await;
}

#[tokio::test]
async fn hero_fields_and_merged_media_pairs_survive_edit_and_toggle() {
    let c = Client::installed_owner().await;
    let visitor = c.visitor();
    let copy = r#"{"zh":"示例","en":"Sample","ja":"例","zh_Hant":"範例"}"#;
    let payload = json!({
        "title":copy,"subtitle":"Summary","media_type":"video","media_url":"/media/example.mp4",
        "poster_url":"/media/example.png","overlay_opacity":83,"overlay_color":"#abc123",
        "cta_text":"Read","cta_url":"/posts","cta_secondary_text":"More","cta_secondary_url":"https://example.invalid/more",
        "text_align":"right","text_color":"dark","is_active":true,"sort_order":7,
        "start_time":"2000-01-01T08:00:00+08:00","end_time":null
    });
    let row = parse(&c.post(BASE, &payload, S::CREATED).await.body);
    let item = format!("{BASE}/{}", row["id"]);
    assert_eq!(row.as_object().unwrap().len(), 20);
    for (k, v) in payload.as_object().unwrap() {
        if k != "start_time" {
            assert_eq!(&row[k], v, "{k}");
        }
    }
    assert_eq!(row["start_time"], "2000-01-01T00:00:00.000000Z");
    assert_eq!(parse(&visitor.get(PUBLIC, S::OK).await), json!([row]));
    for patch in [
        json!({"media_type":"youtube"}),
        json!({"title":"New","media_url":"https://example.invalid/video.mp4"}),
        json!({"end_time":"1999-12-31T23:59:59Z"}),
        json!({"media_url":null}),
        json!({"text_align":"float"}),
        json!({"overlay_opacity":101}),
        json!({"text_color":"blue"}),
        json!({"overlay_color":"#xyzxyz"}),
        json!({"sort_order":-1}),
        json!({"cta_url":"javascript:noop"}),
        json!({"poster_url":"//example.invalid/a"}),
        json!({"title":{"zh":"No"}}),
        json!({"cta_secondary_url":"data:text/plain,test"}),
        json!({"title":r#"{"zh":"\u003cscript\u003e"}"#}),
        json!({"media_type":"video","media_url":"/\\example.invalid/path"}),
    ] {
        let err = parse(&c.put(&item, &patch, S::UNPROCESSABLE_ENTITY).await.body);
        assert_eq!(err["error_code"], "VALIDATION_ERROR");
    }
    assert_eq!(parse(&visitor.get(PUBLIC, S::OK).await), json!([row]));
    let patch = json!({"media_type":"youtube","media_url":"synthetic01","poster_url":null,"cta_secondary_url":null,"start_time":null});
    let changed = parse(&c.put(&item, &patch, S::OK).await.body);
    assert_eq!(changed["media_type"], "youtube");
    assert_eq!(changed["poster_url"], Value::Null);
    assert_eq!(changed["title"], copy);
    assert_eq!(changed["created_at"], row["created_at"]);
    assert_eq!(parse(&visitor.get(PUBLIC, S::OK).await), json!([changed]));
    let toggle = format!("{item}/toggle");
    let disabled = parse(&c.put(&toggle, &json!({}), S::OK).await.body);
    assert_eq!(disabled["is_active"], false);
    assert_eq!(
        parse(&c.get(&format!("{BASE}?is_active=false"), S::OK).await),
        json!([disabled])
    );
    assert_eq!(parse(&visitor.get(PUBLIC, S::OK).await), json!([]));
    c.put(&toggle, &json!({}), S::OK).await;
    c.delete(&item).await;
    assert_eq!(parse(&visitor.get(PUBLIC, S::OK).await), json!([]));
}

#[tokio::test]
async fn hero_accepts_only_structured_addresses_without_fetching_them() {
    let c = Client::installed_owner().await;
    for bad in [
        json!({}),
        json!({"media_type":"video","media_url":"//example.invalid/video"}),
        json!({"media_type":"youtube","media_url":"https://example.invalid/watch?v=synthetic01"}),
        json!({"media_type":"youtube","media_url":"short"}),
        json!({"media_url":" "}),
        json!({"media_url":"file:///fixture.png"}),
        json!({"media_url":"a".repeat(501)}),
        json!({"media_url":"/x","start_time":"2030-01-01T00:00","end_time":"2030-01-01T00:00Z"}),
    ] {
        let err = parse(&c.post(BASE, &bad, S::UNPROCESSABLE_ENTITY).await.body);
        assert_eq!(err["success"], false);
    }
    for url in [
        "https://youtu.be/synthetic01",
        "https://www.youtube.com/watch?v=synthetic01",
        "https://youtube-nocookie.com/embed/synthetic01",
        "https://m.youtube.com/shorts/synthetic01",
    ] {
        c.post(
            BASE,
            &json!({"media_url":url,"media_type":"youtube"}),
            S::CREATED,
        )
        .await;
    }
    let html = c.get(PAGE, S::OK).await;
    assert!(
        !html.contains("<iframe") && !html.contains("src=\"https://") && !html.contains("<video")
    );
    assert_eq!(
        parse(&c.get(PUBLIC, S::OK).await).as_array().unwrap().len(),
        4
    );
}

#[tokio::test]
async fn virtual_hot_slides_are_public_only_and_yield_to_live_sorted_content() -> anyhow::Result<()>
{
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    for n in 0..6 {
        db.publish(
            &format!("demo-{n}"),
            &format!("Post {n}"),
            &"字".repeat(180),
        )
        .await?;
    }
    let visitor = c.visitor();
    let virtuals = parse(&visitor.get("/api/hero/slides?lang=en", S::OK).await);
    let hot = db.hot_posts(5, 30).await?.posts;
    assert_eq!(virtuals.as_array().unwrap().len(), 5);
    for (i, post) in hot.iter().enumerate() {
        let row = &virtuals[i];
        assert_eq!(row["id"], -(i as i64 + 1));
        assert_eq!(row["title"], post.title);
        assert_eq!(row["cta_url"], format!("/posts/{}", post.slug));
        assert_eq!(row["media_url"], "/og-default.png");
        assert_eq!(row["overlay_opacity"], 45);
        assert!(row["subtitle"].as_str().unwrap().chars().count() <= 140);
    }
    assert_eq!(parse(&c.get(BASE, S::OK).await), json!([]));
    c.put(&format!("{BASE}/-1"), &json!({"title":"X"}), S::NOT_FOUND)
        .await;
    for hidden in [
        json!({"media_url":"/a","is_active":false}),
        json!({"media_url":"/b","start_time":"2999-01-01T00:00"}),
        json!({"media_url":"/c","end_time":"2000-01-01T00:00"}),
    ] {
        c.post(BASE, &hidden, S::CREATED).await;
    }
    assert_eq!(parse(&visitor.get(PUBLIC, S::OK).await)[0]["id"], -1);
    for (order, url) in [(2, "/old"), (2, "/recent"), (1, "/first")] {
        let result = parse(
            &c.post(
                BASE,
                &json!({"sort_order":order,"media_url":url}),
                S::CREATED,
            )
            .await
            .body,
        );
        assert_eq!(result["overlay_opacity"], 40);
        assert_eq!(result["text_align"], "center");
    }
    let visible = parse(&visitor.get(PUBLIC, S::OK).await);
    assert_eq!(
        visible
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["media_url"])
            .collect::<Vec<_>>(),
        ["/first", "/recent", "/old"]
    );
    Ok(())
}

#[tokio::test]
async fn hero_forms_save_edit_disable_and_delete_without_live_media() {
    let c = Client::installed_owner().await;
    let page = format!("/en{PAGE}");
    let input = [
        ("action", "save"),
        ("media_url", "/fake.jpg"),
        ("title", "Slide & example"),
        ("is_active", "on"),
        ("text_color", "dark"),
        ("overlay_opacity", "52"),
        ("sort_order", "2"),
    ];
    let response = c.submit(&page, &input, S::SEE_OTHER).await;
    assert_eq!(response.headers[header::LOCATION], page);
    let rows = parse(&c.get(PUBLIC, S::OK).await);
    assert_eq!(rows[0]["overlay_opacity"], 52);
    let id = rows[0]["id"].to_string();
    let html = c.get(&page, S::OK).await;
    assert!(html.contains("Slide &amp; example") && html.contains("Hero slides"));
    let patch = [
        ("action", "save"),
        ("id", &id),
        ("media_url", "/updated.jpg"),
        ("is_active", "on"),
        ("title", ""),
    ];
    c.submit(&page, &patch, S::SEE_OTHER).await;
    let updated = parse(&c.get(PUBLIC, S::OK).await);
    assert_eq!(updated[0]["media_url"], "/updated.jpg");
    assert_eq!(updated[0]["title"], Value::Null);
    c.submit(&page, &[("action", "toggle"), ("id", &id)], S::SEE_OTHER)
        .await;
    assert_eq!(parse(&c.get(PUBLIC, S::OK).await), json!([]));
    c.submit(&page, &[("action", "delete"), ("id", &id)], S::SEE_OTHER)
        .await;
    assert_eq!(parse(&c.get(BASE, S::OK).await), json!([]));
}

#[tokio::test]
async fn legacy_values_are_readable_but_never_embedded_or_accepted_as_a_write() -> anyhow::Result<()>
{
    use rosetta_database::{announcements::Entry, hero::Hero};
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let mut legacy = Entry::<Hero>::new("2020-01-01T00:00:00.000000Z");
    legacy.fields.media_type = "unknown".into();
    legacy.fields.media_url = "/sample.png".into();
    legacy.fields.title = Some("<em>Sample</em>".into());
    legacy.fields.overlay_opacity = 105;
    let stored = db.save_entry(&legacy).await?.unwrap();
    let rows = parse(&c.visitor().get(PUBLIC, S::OK).await);
    assert_eq!(rows[0]["overlay_opacity"], 105);
    assert_eq!(rows[0]["media_type"], "unknown");
    let html = c.get(PAGE, S::OK).await;
    assert!(html.contains("&lt;em&gt;Sample&lt;/em&gt;") && !html.contains("<em>Sample</em>"));
    let item = format!("{BASE}/{}", stored.id);
    c.put(&item, &json!({"sort_order":1}), S::UNPROCESSABLE_ENTITY)
        .await;
    assert_eq!(parse(&c.get(BASE, S::OK).await), rows);
    Ok(())
}
