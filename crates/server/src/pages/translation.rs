use super::*;
use rosetta_database::batch::Filter;
use rosetta_web::pages::{TitleChoice, TranslationForm, TranslationRow};

async fn recent(s: &Service, actor: Staff, headers: &HeaderMap) -> Result<Vec<TitleChoice>> {
    let _guard = s.active_staff_lock(actor, headers).await?;
    Ok(s.db
        .management_posts_for(actor.scope(), Filter::Live, 50, 0)
        .await?
        .into_iter()
        .filter_map(|entry| {
            Some(TitleChoice {
                version: format!("{}:{}", entry.id, entry.revision),
                title: entry.title?,
            })
        })
        .collect())
}

pub(super) async fn show(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
) -> Result<Html<String>> {
    let titles = recent(&s, actor, &headers).await?;
    Ok(Html(s.page(l).translation(
        &titles,
        &TranslationForm::default(),
        None,
    )))
}

fn valid_language(value: &str) -> bool {
    rosetta_web::LANGUAGES
        .iter()
        .any(|(code, _)| *code == value)
}

fn parse(
    form: &mut TranslationForm,
    fields: Vec<(String, String)>,
    titles: &[TitleChoice],
) -> bool {
    form.source.clear();
    form.targets.clear();
    for (key, value) in fields {
        match key.as_str() {
            "source_lang" if form.source.is_empty() && valid_language(&value) => {
                form.source = value
            }
            "target_langs" if valid_language(&value) && !form.targets.contains(&value) => {
                form.targets.push(value)
            }
            "post"
                if titles.iter().any(|t| t.version == value) && !form.selected.contains(&value) =>
            {
                form.selected.push(value)
            }
            "text" if form.text.is_empty() => form.text = value.replace("\r\n", "\n"),
            _ => return false,
        }
    }
    !form.source.is_empty()
        && !form.targets.is_empty()
        && (!form.text.trim().is_empty() || !form.selected.is_empty())
        && form.text.chars().count() <= 10_000
}

pub(super) async fn preview(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    fixtures: Option<Extension<Arc<translate::Translations>>>,
    Form(fields): Form<Vec<(String, String)>>,
) -> Result<Response> {
    let titles = recent(&s, actor, &headers).await?;
    let mut form = TranslationForm::default();
    if !parse(&mut form, fields, &titles) {
        return Ok((
            Status::UNPROCESSABLE_ENTITY,
            Html(s.page(l).translation(&titles, &form, Some(&[]))),
        )
            .into_response());
    }
    let mut rows = Vec::new();
    let selected = titles
        .iter()
        .filter(|t| form.selected.contains(&t.version))
        .map(|t| t.title.as_str());
    let text = (!form.text.trim().is_empty()).then_some(form.text.as_str());
    for original in text.into_iter().chain(selected) {
        for target in &form.targets {
            rows.push(TranslationRow {
                original,
                target,
                result: translate::offline(
                    &form.source,
                    target,
                    original,
                    fixtures.as_ref().map(|f| f.0.as_ref()),
                ),
            });
        }
    }
    Ok(Html(s.page(l).translation(&titles, &form, Some(&rows))).into_response())
}
