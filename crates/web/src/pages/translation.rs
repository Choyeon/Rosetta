use super::*;

pub const TRANSLATE: &str = "/admin/tools/translate";

pub(super) fn title(l: Lang) -> &'static str {
    l.text(
        "离线翻译",
        "Offline translation",
        "オフライン翻訳",
        "離線翻譯",
    )
}

pub struct TitleChoice {
    pub version: String,
    pub title: String,
}

pub struct TranslationForm {
    pub source: String,
    pub targets: Vec<String>,
    pub selected: Vec<String>,
    pub text: String,
}

impl Default for TranslationForm {
    fn default() -> Self {
        Self {
            source: "zh".into(),
            targets: ["en", "ja", "zh_Hant"].map(String::from).into(),
            selected: Vec::new(),
            text: String::new(),
        }
    }
}

pub struct TranslationRow<'a> {
    pub original: &'a str,
    pub target: &'a str,
    pub result: String,
}

impl Page<'_> {
    pub fn translation(
        self,
        titles: &[TitleChoice],
        form: &TranslationForm,
        results: Option<&[TranslationRow<'_>]>,
    ) -> String {
        let l = self.lang;
        let languages = LANGUAGES.into_iter().zip(NAMES);
        let sources = languages
            .clone()
            .map(|((code, _), label)| {
                view! {
                    <option value=code selected=code==form.source>{label}</option>
                }
            })
            .collect_view();
        let targets = languages.clone().map(|((code,_), label)| view!{
            <label><input type="checkbox" name="target_langs" value=code checked=form.targets.iter().any(|t|t==code)/>" "{label}</label>
        }).collect_view();
        let choices = titles.iter().map(|t| view!{
            <label><input type="checkbox" name="post" value=t.version.as_str() checked=form.selected.contains(&t.version)/>" "{t.title.as_str()}</label>
        }).collect_view();
        let html = view!{
            <section class="manager">
                <h1>{title(l)}</h1>
                <p class="muted">{l.text(
                    "输入文本或选择文章标题，可多选。使用本地词表预览，未匹配的内容保留原文。不会修改文章。",
                    "Enter text or select one or more titles. The local glossary keeps unmatched text unchanged. Previews never edit posts.",
                    "テキストを入力するか、記事のタイトルを選択してください。複数選択できます。辞書にない語は原文のままです。記事は変更されません。",
                    "輸入文字或選擇文章標題，可複選。使用本機詞表預覽，未匹配的內容保留原文。不會修改文章。"
                )}</p>
                {results.is_some_and(|rows|rows.is_empty()).then(||view!{
                    <p role="alert">{l.text(
                        "请检查语言选择，输入 10,000 字以内的文本或重新选择文章。",
                        "Check the languages, then enter up to 10,000 characters or reselect your posts.",
                        "言語を確認し、1万文字以内のテキストを入力するか、記事を選び直してください。",
                        "請檢查語言選擇，輸入 10,000 字以內的文字或重新選擇文章。"
                    )}</p>
                })}
                <form class="sheet" action=l.path(TRANSLATE) method="post">
                    <label>{l.text("源语言","Source language","元の言語","來源語言")}<select name="source_lang">{sources}</select></label>
                    <fieldset><legend>{l.text("目标语言","Target languages","翻訳先の言語","目標語言")}</legend>
                        <div class="row">{targets}</div>
                    </fieldset>
                    <label for="translation-text">{l.text("原文","Source text","原文","原文")}</label>
                    <textarea id="translation-text" name="text" maxlength="10000" rows="4">{textarea_value(&form.text)}</textarea>
                    <fieldset>
                        <legend>{l.text("最近发布的文章","Recent published posts","最近の公開記事","最近發佈的文章")}</legend>
                        {titles.is_empty().then(||view!{<p class="muted">{l.text("暂无可选文章","No posts available","選択できる記事はありません","暫無可選文章")}</p>})}
                        {choices}
                    </fieldset>
                    <div class="row">
                        <button class="primary" type="submit">{l.text("预览译文","Preview translations","翻訳をプレビュー","預覽譯文")}</button>
                        <a href=l.path(TRANSLATE)>{l.text("重置","Reset","リセット","重設")}</a>
                    </div>
                </form>
                {results.filter(|rows|!rows.is_empty()).map(|rows|view! {
                    <section class="sheet">
                        <h2>{l.text("翻译结果","Translations","翻訳結果","翻譯結果")}" · "{rows.len()}</h2>
                        {rows.iter().map(|row|{
                            let name = languages.clone().find_map(|((code,_),name)| (code == row.target).then_some(name)).unwrap_or(row.target);
                            view!{<article><h3>{name}</h3>
                                <p class="muted">{row.original}</p>
                                <p>{row.result.as_str()}</p>
                                {(row.result==row.original).then(||view!{<small>{l.text("保留原文","Unchanged","原文のまま","保留原文")}</small>})}
                            </article>}
                        }).collect_view()}
                    </section>
                })}
            </section>
        }.to_html();
        self.document(TRANSLATE, title(l), Scope::Admin, html)
    }
}
