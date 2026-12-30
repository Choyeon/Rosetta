//! Offline inventory and native Customizer forms. No external resources or theme code.
use super::*;

pub const PATH: &str = "/admin/system/themes";

pub struct Card {
    pub slug: String,
    pub name: String,
    pub version: String,
    pub active: bool,
    pub update: bool,
    pub description: String,
    pub settings: String,
    pub accent: Option<String>,
    pub primary: Option<String>,
    pub width: Option<i64>,
}
pub struct Panel {
    pub items: Vec<Card>,
    pub market: Vec<(String, String, String)>,
    pub search: String,
    pub status: String,
    pub error: Option<&'static str>,
}

fn customizer(l: Lang, item: &Card) -> impl IntoView + use<> {
    let export = format!("{}?export={}", l.path(PATH), item.slug);
    let colors = [
        (
            "accent_color",
            item.accent.clone(),
            l.text("强调色", "Accent color", "アクセント色", "強調色"),
        ),
        (
            "primary_color",
            item.primary.clone(),
            l.text("主色", "Primary color", "メイン色", "主色"),
        ),
    ];
    let controls = item.width.is_some() || item.accent.is_some() || item.primary.is_some();
    view! {
        <details>
            <summary>{l.text("自定义主题","Customize","カスタマイズ","自訂主題")}</summary>
            {controls.then(||view!{
                <form method="post" class="sheet">
                    <input type="hidden" name="slug" value=item.slug.clone()/>
                    {colors.into_iter().filter_map(|(key,value,label)|value.map(|v|view!{
                        <label>{label}<input name=key type="color" value=v/></label>
                    })).collect_view()}
                    {item.width.map(|width|view!{
                        <label>{l.text("内容宽度（像素）","Content width (px)","本文幅（px）","內容寬度（像素）")}
                            <input name="layout_width" type="number" min="640" max="1200" required value=width/>
                        </label>
                    })}
                    <button name="action" value="save">{l.text("保存外观","Save appearance","外観を保存","儲存外觀")}</button>
                </form>
            })}
            <form method="post" class="sheet">
                <input type="hidden" name="slug" value=item.slug.clone()/>
                <label>{l.text("主题配置 JSON","Theme settings JSON","テーマ設定 JSON","主題設定 JSON")}
                    <textarea name="settings" rows="10" maxlength="8192" spellcheck="false">{item.settings.clone()}</textarea>
                </label>
                <p>{l.text("导入会重置未填写的字段。","Import resets omitted fields to defaults.","省略した項目は初期値に戻ります。","匯入會重設未填寫的欄位。")}</p>
                <a href=export>{l.text("导出配置","Export settings","設定を書き出す","匯出設定")}</a>
                <button name="action" value="import">{l.text("导入并替换","Import and replace","読み込んで置換","匯入並取代")}</button>
                <button name="action" value="reset">{l.text("恢复默认值","Reset defaults","初期値に戻す","還原預設值")}</button>
            </form>
        </details>
    }
}

fn card(l: Lang, item: Card) -> impl IntoView {
    let preview = format!("/api/themes/active?preview={}", item.slug);
    view! {
        <article class="sheet">
            <h2>{item.name.clone()}" · v"{item.version.clone()}</h2>
            <p><code>{item.slug.clone()}</code>" · "{if item.active{l.text("已激活","Active","有効","已啟用")}else{l.text("已安装","Installed","インストール済み","已安裝")}}</p>
            <p>{item.description.clone()}</p>
            {item.update.then(||view!{<strong>{l.text("有新版本","Update available","更新があります","有新版本")}</strong>})}
            <a href=preview>{l.text("预览公开配置","Preview public settings","公開設定を確認","預覽公開設定")}</a>
            {customizer(l,&item)}
            <form method="post">
                <input type="hidden" name="slug" value=item.slug.clone()/>
                {(!item.active).then(||view!{<button name="action" value="activate">{l.text("激活","Activate","有効にする","啟用")}</button>})}
                <button name="action" value="upgrade">{l.text("同步版本","Sync version","バージョンを同期","同步版本")}</button>
            </form>
            {(!item.active).then(||view!{
                <form method="post">
                    <input type="hidden" name="slug" value=item.slug.clone()/>
                    <label><input name="confirm" type="checkbox" required/>{l.text("确认删除主题及其配置","Delete this theme and its settings","テーマと設定の削除を確認","確認刪除主題及其設定")}</label>
                    <button name="action" value="delete">{l.text("删除","Delete","削除","刪除")}</button>
                </form>
            })}
        </article>
    }
}

impl Page<'_> {
    pub fn themes(self, panel: Panel) -> String {
        let l = self.lang;
        let title = l.text("主题管理", "Themes", "テーマ管理", "主題管理");
        let html=view!{
            <section class="manager">
                <h1>{title}</h1>
                <p>{l.text("仅使用离线示例。预览显示公开配置，不执行主题代码。","Offline samples only. Preview shows public settings. No theme code runs.","オフラインのサンプルのみです。プレビューは公開設定を表示し、テーマコードは実行しません。","僅使用離線範例。預覽顯示公開設定，不執行主題程式碼。")}</p>
                {panel.error.map(|code|view!{<p role="alert">{l.text("操作未保存，请检查配置或主题状态。","Nothing was saved. Check the settings or theme status.","保存できませんでした。設定と状態を確認してください。","操作未儲存，請檢查設定或主題狀態。")}" "<code>{code}</code></p>})}
                <form method="post">
                    <button name="action" value="scan">{l.text("同步本地示例","Sync local samples","ローカル例を同期","同步本機範例")}</button>
                </form>
                <form method="get" action=l.path(PATH)>
                    <label>{l.text("搜索主题","Search themes","テーマを検索","搜尋主題")}<input type="search" name="search" value=panel.search maxlength="100"/></label>
                    <label>{l.text("状态","Status","状態","狀態")}
                        <select name="status">
                            <option value="">{l.text("全部","All","すべて","全部")}</option>
                            <option value="active" selected=panel.status=="active">{l.text("已激活","Active","有効","已啟用")}</option>
                            <option value="inactive" selected=panel.status=="inactive">{l.text("未激活","Inactive","無効","未啟用")}</option>
                        </select>
                    </label>
                    <button>{l.text("筛选","Filter","絞り込み","篩選")}</button>
                </form>
                {panel.items.is_empty().then(||view!{<p>{l.text("没有匹配的主题","No matching themes","該当するテーマはありません","沒有符合的主題")}</p>})}
                {panel.items.into_iter().map(|r|card(l,r)).collect_view()}
                <h2>{l.text("离线市场","Offline catalog","オフラインカタログ","離線市場")}</h2>
                {panel.market.into_iter().map(|(slug,name,version)|view!{
                    <form class="sheet" method="post">
                        <input type="hidden" name="slug" value=slug/>
                        <p>{name}" · v"{version}</p>
                        <button name="action" value="market">{l.text("安装示例","Install sample","サンプルを追加","安裝範例")}</button>
                    </form>
                }).collect_view()}
            </section>
        }.to_html();
        self.document(PATH, title, Scope::Admin, html)
    }
}
