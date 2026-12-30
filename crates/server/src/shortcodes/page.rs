use super::*;
use axum::Form;
use rosetta_web::shortcodes::{Editor, Entry, PATH, REMOVE, SAVE};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PATH), get(index).post(preview_form))
        .route(&l.path(SAVE), post(save))
        .route(&l.path(REMOVE), post(delete))
}

fn page(s: &Service, l: Lang, state: &Editor<'_>) -> Html<String> {
    let snapshot = s.registry();
    let items = snapshot
        .templates
        .iter()
        .map(|(tag, template)| Entry {
            tag,
            description: template.description.as_deref().unwrap_or_default(),
            replacement: &template.replacement,
        })
        .collect::<Vec<_>>();
    Html(s.page(l).shortcodes(&items, state))
}

async fn index(State(s): State<App>, Extension(l): Extension<Lang>, _actor: Staff) -> Html<String> {
    page(&s, l, &Editor::default())
}

async fn preview_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _actor: Staff,
    Form(data): Form<RenderRequest>,
) -> Response {
    let mut state = Editor {
        input: &data.content,
        ..Editor::default()
    };
    match render_response(&s, &data.content) {
        Ok(result) => {
            state.result = Some(&result.rendered);
            page(&s, l, &state).into_response()
        }
        Err(error) => {
            state.error = Some(error.message(l));
            (error.details().0, page(&s, l, &state)).into_response()
        }
    }
}

async fn save(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(data): Form<RegisterRequest>,
) -> Result<Response> {
    let draft = Entry {
        tag: &data.tag,
        replacement: &data.replacement,
        description: data.description.as_deref().unwrap_or_default(),
    };
    match s
        .change_shortcode(actor, &headers, Change::Save(&data))
        .await
    {
        Ok(_) => Ok(redirect(l, PATH)),
        Err(Failure::Invalid) => {
            let error = l.text(
                "请检查标签名、长度和 HTML 白名单。",
                "Check the tag, length and allowed HTML.",
                "タグ名、文字数、許可された HTML を確認してください。",
                "請檢查標籤名、長度及 HTML 白名單。",
            );
            let state = Editor {
                draft,
                error: Some(error),
                ..Editor::default()
            };
            Ok((Status::UNPROCESSABLE_ENTITY, page(&s, l, &state)).into_response())
        }
        Err(error) => Err(error),
    }
}

#[derive(Deserialize)]
struct Removal {
    tag: String,
}

async fn delete(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(data): Form<Removal>,
) -> Result<Response> {
    s.change_shortcode(actor, &headers, Change::Remove(&data.tag))
        .await?;
    Ok(redirect(l, PATH))
}
