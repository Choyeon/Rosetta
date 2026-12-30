//! One set of handlers for the two independent slug namespaces.
use super::*;
use rosetta_database::{Term, TermCount};
use rosetta_web::TermForm;

pub(super) fn routes(l: Lang, kind: Kind) -> Router<App> {
    let index = l.path(kind.path());
    let admin = l.path(&format!("/admin{}", kind.path()));
    Router::new()
        .route(&index, get(public::directory))
        .route(&format!("{index}/{{slug}}"), get(public::archive))
        .route(&admin, get(manage).post(create_form))
        .route(
            &format!("{admin}/{{slug}}/edit"),
            get(edit).post(update_form),
        )
        .route(&format!("{admin}/{{slug}}/delete"), post(delete_form))
        .layer(Extension(kind))
}

pub(super) fn api(kind: Kind) -> Router<App> {
    let base = format!("/api/v1{}", kind.path());
    Router::new()
        .route(&base, get(list).post(create))
        .route(
            &format!("{base}/{{slug}}"),
            get(fetch).put(update).delete(remove),
        )
        .layer(Extension(kind))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Names {
    #[serde(default)]
    slug: String,
    name: String,
    #[serde(default)]
    name_en: String,
    #[serde(default)]
    name_ja: String,
    #[serde(default)]
    name_zh_hant: String,
}

impl Names {
    fn into_term(self, target: Option<String>) -> Result<Term> {
        if let Some(slug) = &target
            && !self.slug.is_empty()
            && &self.slug != slug
        {
            return Err(Failure::InvalidTerm);
        }
        Ok(Term {
            slug: target.unwrap_or(self.slug),
            name: self.name.trim().to_owned(),
            name_en: self.name_en.trim().to_owned(),
            name_ja: self.name_ja.trim().to_owned(),
            name_zh_hant: self.name_zh_hant.trim().to_owned(),
        })
    }
}

impl Service {
    async fn save_term(&self, actor: Staff, kind: Kind, term: &Term, editing: bool) -> Result<()> {
        let names = [&term.name, &term.name_en, &term.name_ja, &term.name_zh_hant];
        if !articles::valid_slug(&term.slug)
            || term.name.is_empty()
            || names.into_iter().any(|name| {
                name.chars().count() > 80
                    || name.contains(['<', '>'])
                    || name.chars().any(char::is_control)
            })
        {
            return Err(Failure::InvalidTerm);
        }
        let _guard = self.staff_lock(actor, None).await?;
        if editing {
            if !self.db.update_term(kind, term).await? {
                return Err(Failure::Missing);
            }
        } else if !self.db.create_term(kind, term).await? {
            return Err(Failure::Duplicate);
        }
        self.changed();
        Ok(())
    }

    async fn delete_term(&self, actor: Staff, kind: Kind, slug: &str) -> Result<()> {
        let _guard = self.staff_lock(actor, None).await?;
        if !self.db.delete_term(kind, slug).await? {
            return Err(Failure::Missing);
        }
        self.changed();
        Ok(())
    }

    async fn term_page(&self, l: Lang, kind: Kind, form: TermForm<'_>) -> Result<Html<String>> {
        let rows = self.db.terms(kind).await?;
        Ok(Html(self.page(l).manage_terms(kind, &rows, form)))
    }
}

async fn list(
    State(s): State<App>,
    Extension(kind): Extension<Kind>,
) -> Result<Json<Success<Vec<TermCount>>>> {
    Ok(ok(s.db.terms(kind).await?))
}

async fn fetch(
    State(s): State<App>,
    Extension(kind): Extension<Kind>,
    Path(slug): Path<String>,
) -> Result<Json<Success<TermCount>>> {
    Ok(ok(s.db.term(kind, &slug).await?.ok_or(Failure::Missing)?))
}

async fn create(
    State(s): State<App>,
    Extension(kind): Extension<Kind>,
    actor: Staff,
    Json(input): Json<Names>,
) -> Result<Response> {
    let term = input.into_term(None)?;
    s.save_term(actor, kind, &term, false).await?;
    Ok((Status::CREATED, ok(term)).into_response())
}

async fn update(
    State(s): State<App>,
    Extension(kind): Extension<Kind>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Names>,
) -> Result<Json<Success<Term>>> {
    let term = input.into_term(Some(slug))?;
    s.save_term(actor, kind, &term, true).await?;
    Ok(ok(term))
}

async fn remove(
    State(s): State<App>,
    Extension(kind): Extension<Kind>,
    actor: Staff,
    Path(slug): Path<String>,
) -> Result<Response> {
    s.delete_term(actor, kind, &slug).await?;
    Ok(ok(json!({"slug":slug})).into_response())
}

async fn manage(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
) -> Result<Html<String>> {
    s.term_page(l, kind, TermForm::default()).await
}

async fn edit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
    Path(slug): Path<String>,
) -> Result<Response> {
    let Some(row) = s.db.term(kind, &slug).await? else {
        return Ok(public::not_found(&s, l));
    };
    Ok(s.term_page(
        l,
        kind,
        TermForm {
            values: Some(&row.term),
            editing: true,
            error: None,
        },
    )
    .await?
    .into_response())
}

fn back(l: Lang, kind: Kind) -> Response {
    redirect(l, &format!("/admin{}", kind.path()))
}

async fn save_form(
    s: &Service,
    actor: Staff,
    l: Lang,
    kind: Kind,
    target: Option<String>,
    input: Names,
) -> Result<Response> {
    let editing = target.is_some();
    let term = input.into_term(target)?;
    match s.save_term(actor, kind, &term, editing).await {
        Ok(()) => Ok(back(l, kind)),
        Err(Failure::Missing) => Ok(public::not_found(s, l)),
        Err(e) => {
            let html = s
                .term_page(
                    l,
                    kind,
                    TermForm {
                        values: Some(&term),
                        editing,
                        error: Some(e.message(l)),
                    },
                )
                .await?;
            Ok((e.details().0, html).into_response())
        }
    }
}

async fn create_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
    Form(input): Form<Names>,
) -> Result<Response> {
    save_form(&s, actor, l, kind, None, input).await
}

async fn update_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
    Path(slug): Path<String>,
    Form(input): Form<Names>,
) -> Result<Response> {
    save_form(&s, actor, l, kind, Some(slug), input).await
}

async fn delete_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
    Path(slug): Path<String>,
) -> Result<Response> {
    match s.delete_term(actor, kind, &slug).await {
        Ok(()) => Ok(back(l, kind)),
        Err(Failure::Missing) => Ok(public::not_found(&s, l)),
        Err(e) => Err(e),
    }
}
