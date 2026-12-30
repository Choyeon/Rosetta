use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Palette {
    System,
    Light,
    Dark,
}

impl Palette {
    pub fn parse(mode: &str) -> Option<Self> {
        match mode {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    // Preserve site.css's media query in system mode. Only override its tokens
    // for an explicit choice, never interpolate a cookie into the stylesheet.
    pub fn css(self) -> &'static str {
        match self {
            Self::System => "",
            Self::Light => {
                ":root{color-scheme:light;--paper:#fff;--wash:#f5f8fb;--ink:#162436;--quiet:#586b7e;--line:#dce4eb;--accent:#036d9e;--accent-ink:#fff;--tint:#eaf5fb;--danger:#b5323b;--ready:#148065}"
            }
            Self::Dark => {
                ":root{color-scheme:dark;--paper:#141c25;--wash:#0e151e;--ink:#ecf2f7;--quiet:#a8b9c9;--line:#30404f;--accent:#77cefa;--accent-ink:#0b1824;--tint:#193447;--danger:#ff979b;--ready:#75dbbf}"
            }
        }
    }
}

impl Page<'_> {
    pub fn preferences(self, selected: Palette) -> String {
        let l = self.lang;
        let title = l.text("显示偏好", "Display preferences", "表示設定", "顯示偏好");
        let choices = [
            (
                Palette::System,
                "system",
                l.text(
                    "跟随系统",
                    "Use system setting",
                    "システムに合わせる",
                    "跟隨系統",
                ),
            ),
            (
                Palette::Light,
                "light",
                l.text("浅色", "Light", "ライト", "淺色"),
            ),
            (
                Palette::Dark,
                "dark",
                l.text("深色", "Dark", "ダーク", "深色"),
            ),
        ];
        let html = view! {
            <section class="sheet"><h1>{title}</h1>
                <p>{l.text("此偏好仅保存在当前浏览器，适用于公开页面。","This browser remembers your choice for public pages.","このブラウザーの公開ページにのみ適用されます。","此偏好僅儲存在目前瀏覽器，適用於公開頁面。")}</p>
                <form method="post" action=l.path("/settings")>
                    <fieldset><legend>{l.text("配色","Color scheme","配色","配色")}</legend>
                        {choices.into_iter().map(|(mode, value, label)| view! {
                            <label><input type="radio" name="mode" value=value checked=mode==selected/>{label}</label>
                        }).collect_view()}
                    </fieldset>
                    <button class="primary">{l.text("保存偏好","Save preference","設定を保存","儲存偏好")}</button>
                </form>
            </section>
        }.to_html();
        self.document("/settings", title, Scope::Preview, html)
    }
}
