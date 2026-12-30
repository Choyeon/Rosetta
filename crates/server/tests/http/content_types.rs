use super::*;
use StatusCode as S;
use announcements::parse;

const BASE: &str = "/api/admin/content-types";
const PUBLIC: &str = "/api/content-types";
const PANEL: &str = "/admin/content/content-types";
const ITEM: &str = "/api/admin/content-types/event-1";

fn definition() -> Value {
    json!({"key":"event-1","name":"Event","icon":"calendar","description":"Label",
        "fields":[{"key":"venue","label":"Venue","required":true},
        {"key":"kind","label":"Kind","field_type":"select","options":[" A ","B"],"default":"A"}]})
}

#[tokio::test]
async fn definitions_are_staff_only_and_public_projection_refreshes() {
    let owner = Client::installed_owner().await;
    let (admin, _) = users::add(&owner, "typeadmin", "admin").await;
    let (editor, _) = users::add(&owner, "typewriter", "editor").await;
    let guest = owner.visitor();
    let data = definition();
    assert_eq!(parse(&guest.get(PUBLIC, S::OK).await), json!([]));
    for (client, status, code) in [
        (&guest, S::UNAUTHORIZED, "UNAUTHORIZED"),
        (&editor, S::FORBIDDEN, "FORBIDDEN"),
    ] {
        client.get(PANEL, S::SEE_OTHER).await;
        for (m, url) in [
            (Method::GET, BASE),
            (Method::POST, BASE),
            (Method::PUT, ITEM),
            (Method::DELETE, ITEM),
        ] {
            let err = parse(
                &client
                    .request(m.clone(), url, Some(ORIGIN), Some(&data), status)
                    .await
                    .body,
            );
            assert_eq!(err["error_code"], code);
            if m != Method::GET {
                owner
                    .request(
                        m,
                        url,
                        Some("https://other.invalid"),
                        Some(&data),
                        S::FORBIDDEN,
                    )
                    .await;
            }
        }
    }
    let saved = parse(&admin.post(BASE, &data, S::CREATED).await.body);
    assert_eq!(saved["posts_count"], 0);
    assert_eq!(saved["fields"][0]["field_type"], "text");
    assert_eq!(saved["fields"][1]["options"], json!(["A", "B"]));
    assert_eq!(parse(&owner.get(BASE, S::OK).await), json!([saved]));
    assert_eq!(
        parse(&admin.post(BASE, &data, S::CONFLICT).await.body)["error_code"],
        "CONFLICT"
    );
    admin
        .post(BASE, &json!({"key":"book","name":"Book"}), S::CREATED)
        .await;
    let public = parse(&guest.get(PUBLIC, S::OK).await);
    assert_eq!(public[0]["key"], "book");
    assert_eq!(public[1].as_object().unwrap().len(), 5);
    for key in ["key", "name", "icon", "description", "fields"] {
        assert_eq!(public[1][key], saved[key]);
    }
    let patch = json!({"icon":null,"name":"Meetup"});
    let updated = parse(&admin.put(ITEM, &patch, S::OK).await.body);
    assert!(updated["icon"].is_null());
    assert_eq!(updated["fields"], saved["fields"]);
    assert_eq!(parse(&guest.get(PUBLIC, S::OK).await)[1]["name"], "Meetup");
    let empty = parse(&admin.put(ITEM, &json!({"fields":[]}), S::OK).await.body);
    assert_eq!(empty["fields"], json!([]));
    admin.delete(ITEM).await;
    assert_eq!(
        parse(&guest.get(PUBLIC, S::OK).await)
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        parse(&admin.put(ITEM, &patch, S::NOT_FOUND).await.body)["error_code"],
        "NOT_FOUND"
    );
    admin
        .request(Method::DELETE, ITEM, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
}

#[tokio::test]
async fn typed_fields_and_immutable_keys_reject_invalid_writes() {
    let owner = Client::installed_owner().await;
    for key in ["", "Wrong", "bad.dot", "-leading", "中文", &"x".repeat(51)] {
        owner
            .post(
                BASE,
                &json!({"key":key,"name":"test"}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
    }
    let saved = parse(&owner.post(BASE, &definition(), S::CREATED).await.body);
    for patch in [
        json!({"key":"event-1"}),
        json!({"extra":1}),
        json!({"name":""}),
        json!({"icon":"x".repeat(65)}),
        json!({"description":"x".repeat(513)}),
        json!({"fields":[{"key":"a","label":"a"},{"key":"a","label":"b"}]}),
        json!({"fields":(0..51).map(|i|json!({"key":format!("f{i}"),"label":"f"})).collect::<Vec<_>>()}),
    ] {
        let err = parse(&owner.put(ITEM, &patch, S::UNPROCESSABLE_ENTITY).await.body);
        assert_eq!(err["error_code"], "VALIDATION_ERROR");
        assert!(err["errors"][0]["field"].is_string());
    }
    for field in [
        json!({"key":"bad-key","label":"X"}),
        json!({"key":"x","label":"X","field_type":"custom"}),
        json!({"key":"x","label":"X","extra":"unused"}),
        json!({"key":"x","label":"X","options":["x"]}),
        json!({"key":"x","label":"X","field_type":"select"}),
        json!({"key":"x","label":"X","field_type":"select","options":[" x","x"]}),
        json!({"key":"x","label":"X","field_type":"select","options":["  "]}),
    ] {
        owner
            .put(ITEM, &json!({"fields":[field]}), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    owner.put(ITEM, &json!({"fields":null}), S::CONFLICT).await;
    assert_eq!(parse(&owner.get(BASE, S::OK).await), json!([saved]));
}

#[tokio::test]
async fn type_forms_escape_json_and_keep_revisions() {
    let owner = Client::installed_owner().await;
    let fields = r#"[{"key":"a","label":"A","default":"</textarea><script>fixture</script>"}]"#;
    let data = [
        ("action", "create"),
        ("key", "event-1"),
        ("name", "Event"),
        ("fields", fields),
    ];
    owner.submit(PANEL, &data, S::SEE_OTHER).await;
    for prefix in ["", "/ja", "/en", "/zh_Hant"] {
        let url = format!("{prefix}{PANEL}");
        let html = owner.get(&url, S::OK).await;
        assert!(html.contains(&format!("action=\"{url}\"")) && html.contains("name=\"fields\""));
        assert!(html.contains("&lt;/textarea&gt;") && !html.contains("<script>fixture"));
    }
    let mut edit = data.to_vec();
    edit[0] = ("action", "update");
    edit[2] = ("name", "Changed");
    edit.extend([("id", "1"), ("revision", "1")]);
    owner.submit(PANEL, &edit, S::SEE_OTHER).await;
    owner.submit(PANEL, &edit, S::CONFLICT).await;
    assert_eq!(parse(&owner.get(PUBLIC, S::OK).await)[0]["name"], "Changed");
    owner
        .submit(
            PANEL,
            &[
                ("action", "delete"),
                ("key", "event-1"),
                ("id", "1"),
                ("revision", "2"),
                ("confirm", "yes"),
            ],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(parse(&owner.get(PUBLIC, S::OK).await), json!([]));
}
