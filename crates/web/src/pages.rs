use super::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rosetta_database::pages::{Localized, StandalonePage};

mod about_editor;
mod panel;
mod preferences;
mod search;
mod seo;
pub mod site;
mod translation;
mod wallpapers;
pub use about_editor::{ABOUT_EDITOR, ABOUT_LIMIT};
pub use panel::{Dashboard, PATH};
pub use preferences::Palette;
pub use search::Search;
pub use translation::{TRANSLATE, TitleChoice, TranslationForm, TranslationRow};
pub use wallpapers::{WALLPAPERS, Wallpaper};

pub fn page_path(slug: &str) -> String {
    const SEGMENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_');
    format!("/{}", utf8_percent_encode(slug, SEGMENT))
}

fn localized(l: Lang, map: &Localized) -> Option<&str> {
    [LANGUAGES[l as usize].0, "zh", "en", "ja", "zh_Hant"]
        .into_iter()
        .filter_map(|key| map.get(key))
        .find(|s| !s.trim().is_empty())
        .map(String::as_str)
}

impl Page<'_> {
    pub fn standalone(self, row: &StandalonePage) -> String {
        let title = localized(self.lang, &row.data.title).unwrap_or(&row.data.slug);
        let body = localized(self.lang, &row.data.content).unwrap_or_default();
        let html=view! {
            <article class="sheet"><h1>{title}</h1>
                <div class="prose">{body.split('\n').map(|line|view!{<p>{line}</p>}).collect_view()}</div>
            </article>
        }.to_html();
        self.document(&page_path(&row.data.slug), title, Scope::Public, html)
    }

    pub fn about(self, body: &str, description: &str, show_wallpapers: bool) -> String {
        let l = self.lang;
        let title = l.text(
            "关于本站",
            "About this site",
            "このサイトについて",
            "關於本站",
        );
        let html=view!{
            <article class="sheet">
                <h1>{title}</h1>
                {(!body.is_empty()).then(||view!{<div class="prose">{body.lines().map(|line|view!{<p>{line}</p>}).collect_view()}</div>})}
                {body.is_empty().then(||view!{
                    <h2>{self.site}</h2>
                    <p>{description}</p>
                    <nav class="row">
                        <a href=l.path("/posts")>{l.text("阅读文章","Read posts","記事を読む","閱讀文章")}</a>
                        <a href=l.path("/gallery")>{l.text("浏览图库","Browse the gallery","ギャラリーを見る","瀏覽圖庫")}</a>
                    </nav>
                })}
                {show_wallpapers.then(||view!{<a href=l.path(WALLPAPERS)>{wallpapers::title(l)}</a>})}
            </article>
        }.to_html();
        self.document("/about", title, Scope::Public, html)
    }
}
