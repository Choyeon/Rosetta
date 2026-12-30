use super::*;
use db::{Incoming, MAX_ROWS, Package};
use std::collections::{BTreeMap, HashSet};

const ARTICLES: &[&str] = &[
    "posts.json",
    "categories.json",
    "tags.json",
    "export_info.json",
];
const BACKUP: &[&str] = &[
    "posts.json",
    "categories.json",
    "tags.json",
    "manifest.json",
    "comments.json",
    "users.json",
    "media.json",
    "friend_links.json",
    "navigations.json",
    "pages.json",
    "announcements.json",
    "hero_slides.json",
    "site_config.json",
    "post_series.json",
];
const INVALID: Error = Error::Bad("Invalid article, taxonomy, or backup data");
type Files = BTreeMap<String, Vec<u8>>;

#[derive(Deserialize)]
#[serde(untagged)]
enum Text {
    Plain(String),
    Localized(BTreeMap<String, String>),
}
impl Text {
    fn get(&self, lang: &str) -> &str {
        match self {
            Self::Plain(v) if lang == "zh" => v,
            Self::Plain(_) => "",
            Self::Localized(map) => map.get(lang).map_or("", String::as_str),
        }
    }
    fn primary(&self) -> String {
        ["zh", "en", "ja", "zh_Hant"]
            .into_iter()
            .map(|key| self.get(key))
            .find(|v| !v.trim().is_empty())
            .unwrap_or("")
            .to_owned()
    }
}
#[derive(Deserialize)]
struct Label {
    slug: String,
    name: Text,
}
#[derive(Deserialize)]
struct Reference {
    slug: String,
}
#[derive(Deserialize)]
struct Row {
    slug: String,
    title: Text,
    content: Text,
    status: Option<String>,
    category: Option<Reference>,
    category_slug: Option<String>,
    tags: Option<Vec<Reference>>,
    tag_slugs: Option<Vec<String>>,
    created_at: Option<String>,
    published_at: Option<String>,
    is_pinned: Option<bool>,
    views: Option<i64>,
    has_password: Option<bool>,
    visibility: Option<String>,
}
fn validate(row: Incoming) -> Result<Incoming> {
    use articles::{Article, Intent};
    let check = Article {
        slug: row.slug.clone(),
        title: row.title.clone(),
        body: row.body.clone(),
        category: row.category.clone(),
        tags: Some(row.tags.clone()),
        version: None,
        receipt: None,
        series_id: None,
        series_order: None,
    };
    check
        .validate(
            &row.slug,
            if row.draft {
                Intent::Draft
            } else {
                Intent::Publish
            },
        )
        .map_err(|_| INVALID)?;
    if row.views < 0
        || row.category.as_deref() == Some("")
        || row.title.chars().any(char::is_control)
    {
        return Err(INVALID);
    }
    Ok(row)
}
fn article(row: Row) -> Result<Incoming> {
    let draft = match row.status.as_deref().unwrap_or("draft") {
        "published" => false,
        "draft" => true,
        _ => return Err(INVALID),
    };
    // Never convert a restricted legacy post into a public article.
    if row.has_password.unwrap_or(false) || row.visibility.as_deref().is_some_and(|s| s != "public")
    {
        return Err(Error::Bad("Protected articles cannot be imported"));
    }
    let category = row.category.map(|c| c.slug).or(row.category_slug);
    let tags = row
        .tags
        .map(|tags| tags.into_iter().map(|t| t.slug).collect())
        .or(row.tag_slugs)
        .unwrap_or_default();
    validate(Incoming {
        slug: row.slug,
        title: row.title.primary(),
        body: row.content.primary(),
        draft,
        category,
        tags,
        pinned: row.is_pinned.unwrap_or(false),
        views: row.views.unwrap_or(0),
        created: row
            .created_at
            .as_deref()
            .map(|s| export::date(s, false))
            .transpose()?,
        published: row
            .published_at
            .as_deref()
            .map(|s| export::date(s, false))
            .transpose()?,
    })
}

// Enforce the model limit while deserializing, before allocating a potentially
// huge vector of tiny objects. All model files must contain a JSON array.
fn rows<T: serde::de::DeserializeOwned>(files: &Files, name: &str) -> Result<Vec<T>> {
    let Some(raw) = files.get(name) else {
        return Ok(Vec::new());
    };
    use serde::de::{SeqAccess, Visitor};
    struct Rows<'a, T>(&'a mut Vec<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Rows<'_, T> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("model rows")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
            while let Some(row) = seq.next_element()? {
                self.0.push(row);
                if self.0.len() > MAX_ROWS {
                    return Err(serde::de::Error::custom("row limit"));
                }
            }
            Ok(())
        }
    }
    let mut list = Vec::new();
    let mut decoder = serde_json::Deserializer::from_slice(raw);
    serde::Deserializer::deserialize_seq(&mut decoder, Rows(&mut list))
        .and_then(|()| decoder.end())
        .map_err(|_| {
            if list.len() > MAX_ROWS {
                Error::Size
            } else {
                INVALID
            }
        })?;
    Ok(list)
}
fn manifest(files: &Files, package: &Package) -> Result<usize> {
    #[derive(Deserialize)]
    struct Manifest {
        version: String,
        counts: BTreeMap<String, usize>,
    }
    let meta: Manifest =
        serde_json::from_slice(files.get("manifest.json").ok_or(INVALID)?).map_err(|_| INVALID)?;
    if meta.version != PROFILE && meta.version != "1.0" {
        return Err(Error::Bad("Unsupported backup version"));
    }
    let mut skipped = 0;
    for &name in BACKUP {
        if name == "manifest.json" {
            continue;
        }
        let key = name.trim_end_matches(".json");
        if !files.contains_key(name) {
            if key == "post_series" && meta.version == "1.0" && !meta.counts.contains_key(key) {
                continue;
            }
            return Err(INVALID);
        }
        let count = *meta.counts.get(key).ok_or(INVALID)?;
        if count > MAX_ROWS {
            return Err(Error::Size);
        }
        let expected = match key {
            "posts" => package.posts.len(),
            "categories" | "tags" => package
                .terms
                .iter()
                .filter(|(k, _)| (*k == Kind::Category) == (key == "categories"))
                .count(),
            _ => {
                skipped += count;
                let rows = rows::<BTreeMap<String, serde::de::IgnoredAny>>(files, name)?;
                if key == "site_config" && meta.version == PROFILE && rows.is_empty() {
                    count
                } else {
                    rows.len()
                }
            }
        };
        if expected != count {
            return Err(Error::Bad("Backup counts do not match"));
        }
    }
    Ok(skipped)
}

pub(super) fn parse(bytes: &[u8], action: Action) -> Result<Option<(Package, usize)>> {
    if action == Action::Markdown {
        let text = std::str::from_utf8(bytes).map_err(|_| Error::Bad("Expected UTF-8 Markdown"))?;
        let mut lines = text.trim_start_matches('\u{feff}').lines();
        if lines.next() != Some("---") {
            return Ok(None);
        }
        let (mut title, mut slug, mut closed) = ("Untitled", None, false);
        for line in lines.by_ref() {
            if line == "---" {
                closed = true;
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                match k.trim() {
                    "title" => title = v.trim(),
                    "slug" => slug = Some(v.trim().to_owned()),
                    _ => {}
                }
            }
        }
        if !closed {
            return Ok(None);
        }
        let slug = slug.unwrap_or_else(|| {
            title
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("-")
        });
        let row = validate(Incoming {
            slug,
            title: title.to_owned(),
            body: lines.collect::<Vec<_>>().join("\n").trim().to_owned(),
            draft: true,
            category: None,
            tags: vec![],
            pinned: false,
            created: None,
            published: None,
            views: 0,
        })?;
        return Ok(Some((
            Package {
                terms: Vec::new(),
                posts: vec![row],
            },
            0,
        )));
    }
    let restore = action == Action::Restore;
    let files = archive::read(bytes, if restore { BACKUP } else { ARTICLES })?;
    let mut package = Package::default();
    for (key, kind) in [
        ("categories.json", Kind::Category),
        ("tags.json", Kind::Tag),
    ] {
        let mut seen = HashSet::new();
        for label in rows::<Label>(&files, key)? {
            let n = &label.name;
            if !articles::valid_slug(&label.slug)
                || !seen.insert(label.slug.clone())
                || ["zh", "en", "ja", "zh_Hant"]
                    .iter()
                    .map(|key| n.get(key))
                    .any(|s| {
                        s.chars().count() > 80
                            || s.chars().any(char::is_control)
                            || s.contains(['<', '>'])
                    })
                || n.primary().trim().is_empty()
            {
                return Err(INVALID);
            }
            package.terms.push((
                kind,
                rosetta_database::Term {
                    slug: label.slug,
                    name: n.primary(),
                    name_en: n.get("en").into(),
                    name_ja: n.get("ja").into(),
                    name_zh_hant: n.get("zh_Hant").into(),
                },
            ));
        }
    }
    let mut seen = HashSet::new();
    for p in rows::<Row>(&files, "posts.json")? {
        if !seen.insert(p.slug.clone()) {
            return Err(Error::Bad("Duplicate article slug"));
        }
        package.posts.push(article(p)?);
    }
    let inventory = if restore {
        manifest(&files, &package)?
    } else {
        0
    };
    Ok(Some((package, inventory)))
}
