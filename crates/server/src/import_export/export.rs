use super::*;
use archive::Archive;
use db::{Label, Snapshot};
use std::collections::BTreeMap;
use time::{
    Date, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339,
    macros::format_description,
};

#[derive(Default, Deserialize)]
pub(super) struct Options {
    from: Option<String>,
    to: Option<String>,
    scope: Option<String>,
    include_drafts: Option<bool>,
    include_content: Option<bool>,
    format: Option<String>,
    lang: Option<String>,
}
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Full,
    Posts,
    Markdown,
}

pub(super) fn date(raw: &str, end: bool) -> Result<String> {
    let at = Date::parse(raw, format_description!("[year]-[month]-[day]"))
        .ok()
        .map(|v| v.midnight().assume_utc())
        .or_else(|| OffsetDateTime::parse(raw, &Rfc3339).ok())
        .or_else(|| OffsetDateTime::parse(&format!("{raw}Z"), &Rfc3339).ok())
        .and_then(|v| v.checked_to_offset(UtcOffset::UTC))
        .ok_or(Error::Bad("Invalid UTC date"))?;
    let at = if end && at.time().as_hms() == (0, 0, 0) {
        at.replace_time(time::macros::time!(23:59:59.999999999))
    } else {
        at
    };
    at.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z"
    ))
    .map_err(|_| Error::Bad("Invalid UTC date"))
}
fn bound(raw: Option<&str>, end: bool) -> Result<Option<String>> {
    raw.filter(|s| !s.is_empty())
        .map(|v| date(v, end))
        .transpose()
}
fn now() -> Result<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|_| Error::Internal)
}

pub(super) async fn info_snapshot(s: &Service, actor: Staff) -> Result<Snapshot> {
    s.db.transfer_snapshot(
        db::Filter {
            drafts: true,
            author: actor.scope(),
            ..Default::default()
        },
        false,
        true,
        true,
    )
    .await
    .map_err(db_error)
}
pub(super) async fn info(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let user = s.current(&headers).await?;
    let snapshot = info_snapshot(&s, actor).await?;
    Ok(Json(
        json!({"counts":snapshot.counts,"total":snapshot.counts.values().sum::<i64>(),"queried_at":now()?,"queried_by":user.username}),
    ))
}
pub(super) async fn full(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
) -> Result<Response> {
    download(&s, actor, &headers, Mode::Full, Options::default()).await
}
pub(super) async fn posts(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Query(opts): Query<Options>,
) -> Result<Response> {
    download(&s, actor, &headers, Mode::Posts, opts).await
}
pub(super) async fn markdown(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Query(opts): Query<Options>,
) -> Result<Response> {
    download(&s, actor, &headers, Mode::Markdown, opts).await
}
async fn download(
    s: &Service,
    actor: Staff,
    headers: &HeaderMap,
    mode: Mode,
    opts: Options,
) -> Result<Response> {
    if mode == Mode::Posts && opts.format.as_deref().unwrap_or("json") != "json" {
        return Err(Error::Bad("Only JSON ZIP is supported"));
    }
    let drafts = mode == Mode::Full
        || (mode == Mode::Posts
            && opts.include_drafts.unwrap_or(false)
            && opts.scope.as_deref() != Some("published"));
    let content = mode != Mode::Posts || opts.include_content.unwrap_or(true);
    let filter = db::Filter {
        author: actor.scope(),
        drafts,
        from: bound(opts.from.as_deref(), false)?,
        to: bound(opts.to.as_deref(), true)?,
    };
    if let (Some(start), Some(end)) = (&filter.from, &filter.to)
        && start > end
    {
        return Err(Error::Bad("Invalid date range"));
    }
    let user = s.current(headers).await?;
    let snap =
        s.db.transfer_snapshot(filter, content, mode == Mode::Full, false)
            .await
            .map_err(db_error)?;
    let at = now()?;
    let kind = match mode {
        Mode::Markdown => "markdown",
        Mode::Full => "backup",
        _ => "export",
    };
    let filename = format!(
        "attachment; filename=rosetta_{kind}_{}.zip",
        at[..19].replace(['-', ':'], "").replace('T', "_")
    );
    let bytes = tokio::task::spawn_blocking(move || {
        if mode == Mode::Markdown {
            to_markdown(snap, opts.lang.as_deref().unwrap_or("zh"), at)
        } else {
            to_json(snap, mode, content, drafts, at, user.username)
        }
    })
    .await
    .map_err(|_| Error::Internal)??;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (header::CONTENT_DISPOSITION, &filename),
        ],
        bytes,
    )
        .into_response())
}
fn labels(snapshot: &Snapshot) -> BTreeMap<(&str, &str), &Label> {
    snapshot
        .labels
        .iter()
        .map(|l| ((l.kind.as_str(), l.term.slug.as_str()), l))
        .collect()
}
fn name(l: &Label, lang: &str) -> String {
    let t = &l.term;
    let v = match lang {
        "ja" => &t.name_ja,
        "en" => &t.name_en,
        "zh_Hant" => &t.name_zh_hant,
        _ => &t.name,
    };
    if v.is_empty() {
        t.name.clone()
    } else {
        v.clone()
    }
}
fn to_markdown(snap: Snapshot, lang: &str, at: String) -> Result<Vec<u8>> {
    let labels = labels(&snap);
    let mut zip = Archive::default();
    for p in &snap.posts {
        if !articles::valid_slug(&p.slug) || p.title.chars().any(char::is_control) {
            return Err(Error::Bad("Invalid Markdown entry"));
        }
        let mut doc = format!(
            "---\ntitle: {}\nslug: {}\ndate: {}\n",
            p.title,
            p.slug,
            p.published_at.as_deref().unwrap_or("")
        );
        let mut tags = Vec::new();
        for (kind, slug) in &p.terms {
            let l = labels
                .get(&(kind.as_str(), slug.as_str()))
                .ok_or(Error::Internal)?;
            let text = name(l, lang);
            if kind == "category" {
                doc.push_str(&format!("category: {text}\n"));
            } else {
                tags.push(text);
            }
        }
        if !tags.is_empty() {
            doc.push_str(&format!("tags: [{}]\n", tags.join(", ")));
        }
        doc.push_str("---\n\n");
        doc.push_str(&p.body);
        // Avoid collisions with README.md on case-insensitive filesystems
        // and Windows device names, even when a valid slug uses one.
        let filename = if matches!(p.slug.as_str(), "readme" | "con" | "prn" | "aux" | "nul")
            || (p.slug.len() == 4
                && (p.slug.starts_with("com") || p.slug.starts_with("lpt"))
                && p.slug.as_bytes()[3].is_ascii_digit())
        {
            format!("_{}.md", p.slug)
        } else {
            format!("{}.md", p.slug)
        };
        zip.add(&filename, doc.as_bytes())?;
    }
    zip.add(
        "README.md",
        format!(
            "# Rosetta Blog Export\n\nExported at: {at}\nTotal posts: {}\n",
            snap.posts.len()
        )
        .as_bytes(),
    )?;
    Ok(zip.finish())
}
fn add_json(zip: &mut Archive, key: &str, value: &impl Serialize) -> Result<()> {
    zip.add(
        &format!("{key}.json"),
        &serde_json::to_vec(value).map_err(|_| Error::Internal)?,
    )
}
fn to_json(
    snap: Snapshot,
    mode: Mode,
    content: bool,
    drafts: bool,
    at: String,
    username: String,
) -> Result<Vec<u8>> {
    let mut zip = Archive::default();
    let labels = labels(&snap);
    let mut posts = vec![b'['];
    for p in &snap.posts {
        let mut tags = Vec::new();
        let mut category = None;
        for (kind, slug) in &p.terms {
            let l = labels
                .get(&(kind.as_str(), slug.as_str()))
                .ok_or(Error::Internal)?;
            let entry = json!({"id":l.id,"slug":slug});
            if kind == "category" {
                category = Some(entry);
            } else {
                tags.push(entry);
            }
        }
        let mut row = json!({"id":p.id,"slug":p.slug,"title":{"zh":p.title},"status":if p.published_at.is_some(){"published"}else{"draft"},
            "subtitle":null,"source":null,"source_url":null,"cover_image":null,"excerpt":null,"category":category,"tags":tags,
            "allow_comments":true,"has_password":false,"is_pinned":p.is_pinned,"views":p.views,
            "created_at":p.created_at,"published_at":p.published_at});
        if mode == Mode::Full {
            row["category_slug"] = row["category"]["slug"].clone();
            row["tag_slugs"] = json!(tags.iter().map(|t| &t["slug"]).collect::<Vec<_>>());
        }
        if content {
            row["content"] = json!({"zh":p.body});
        }
        if posts.len() > 1 {
            posts.push(b',');
        }
        serde_json::to_writer(&mut posts, &row).map_err(|_| Error::Internal)?;
        if posts.len() >= MAX_BYTES {
            return Err(Error::Size);
        }
    }
    posts.push(b']');
    zip.add("posts.json", &posts)?;
    for (key, kind) in [("categories", "category"), ("tags", "tag")] {
        let rows=snap.labels.iter().filter(|l|l.kind==kind).map(|l|{
            let t=&l.term;
            json!({"id":l.id,"slug":t.slug,"name":{"zh":t.name,"en":t.name_en,"ja":t.name_ja,"zh_Hant":t.name_zh_hant},"is_active":true,"icon":null,"color":null})
        }).collect::<Vec<_>>();
        add_json(&mut zip, key, &rows)?;
    }
    if mode == Mode::Full {
        for (key, ids) in snap.inventory {
            add_json(
                &mut zip,
                key,
                &ids.into_iter()
                    .map(|id| json!({"id":id}))
                    .collect::<Vec<_>>(),
            )?;
        }
        add_json(&mut zip, "site_config", &json!([]))?;
        add_json(
            &mut zip,
            "manifest",
            &json!({"version":PROFILE,"created_at":at,"exported_by":username,
            "counts":snap.counts,"restorable":["categories","tags","posts"],"configuration":"count_only","inventory_only":true}),
        )?;
    } else {
        add_json(
            &mut zip,
            "export_info",
            &json!({"exported_at":at,"exported_by":username,"posts_count":snap.posts.len(),"include_drafts":drafts,"include_content":content}),
        )?;
    }
    Ok(zip.finish())
}
