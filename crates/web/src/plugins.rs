//! Server-rendered administration of the offline catalog. Never embed plugin HTML.
use super::*;
use rosetta_database::plugins::Plugin;

pub const PATH: &str = "/admin/system/plugins";
pub const RSS: &str = "/admin/plugins/guestbook-rss/settings";
pub const UPLOAD: &str = "/admin/system/plugins/upload";

pub struct Panel {
    pub rows: Vec<(Plugin, String, bool)>,
    pub owner: bool,
    pub search: String,
    pub status: String,
    pub sample: &'static str,
    pub address: &'static str,
    pub failed: Vec<String>,
}

fn status(l: Lang, s: &str) -> &'static str {
    match s {
        "active" => l.text("已启用", "Active", "有効", "已啟用"),
        "inactive" => l.text("已停用", "Inactive", "無効", "已停用"),
        "error" => l.text("异常", "Error", "エラー", "異常"),
        _ => l.text("已安装", "Installed", "インストール済み", "已安裝"),
    }
}

fn actions(l: Lang) -> impl IntoView {
    view! {
        <option value="activate">{l.text("启用","Activate","有効にする","啟用")}</option>
        <option value="deactivate">{l.text("停用","Deactivate","無効にする","停用")}</option>
        <option value="upgrade">{l.text("同步版本","Upgrade","更新","同步版本")}</option>
        <option value="delete">{l.text("删除","Delete","削除","刪除")}</option>
    }
}

fn packages(l: Lang, p: &Panel) -> impl IntoView + use<> {
    let install = l.text("安装", "Install", "インストール", "安裝");
    view! {
        <details class="sheet">
            <summary>{l.text("安装与离线市场","Install and offline market","インストールとオフライン市場","安裝與離線市場")}</summary>
            <form method="post">
                <label>{l.text("本地清单","Local manifest","ローカル定義","本機清單")}
                    <select name="slug"><option>"guestbook-rss"</option><option>"offline-demo"</option></select>
                </label>
                <button name="action" value="local">{install}</button>
            </form>
            <form method="post">
                <p>"Offline Demo · 1.0.0"</p>
                <button name="action" value="market">{l.text("从市场安装","Install from market","市場から追加","從市場安裝")}</button>
            </form>
            <form method="post">
                <label>{l.text("模拟远程地址","Simulated remote URL","模擬 URL","模擬遠端網址")}
                    <input type="url" name="url" required value=p.address/>
                </label>
                <label>"SHA-256"<input name="checksum" maxlength="64"/></label>
                <button name="action" value="remote">{install}</button>
            </form>
            <a download="offline-demo.zip" href=format!("data:application/zip;base64,{}",p.sample)>{l.text("下载唯一可用的示例包","Download the accepted sample ZIP","専用サンプルを保存","下載唯一可用的範例包")}</a>
            <form method="post" action=l.path(UPLOAD) enctype="multipart/form-data">
                <label>{l.text("合成 ZIP","Sample ZIP","サンプル ZIP","合成 ZIP")}<input name="file" type="file" accept=".zip" required/></label>
                <button>{install}</button>
            </form>
        </details>
        <form method="post" class="sheet">
            <fieldset><legend>{l.text("批量操作","Bulk actions","一括操作","批次操作")}</legend>
            {p.rows.iter().map(|(r,_,_)|view!{
                <label><input type="checkbox" name=format!("item.{}",r.manifest.slug)/>{r.manifest.name.clone()}</label>
            }).collect_view()}
            <select name="operation">{actions(l)}</select>
            <button name="action" value="bulk">{l.text("应用到所选插件","Apply to selection","選択項目に適用","套用至所選外掛")}</button>
            </fieldset>
        </form>
    }
}

fn card(l: Lang, row: (Plugin, String, bool), owner: bool) -> impl IntoView {
    let (r, settings, newer) = row;
    let slug = r.manifest.slug;
    let active = r.status == "active";
    let label = if active {
        l.text("停用", "Deactivate", "無効にする", "停用")
    } else {
        l.text("启用", "Activate", "有効にする", "啟用")
    };
    view! {
        <article class="sheet">
            <h2><a href=l.path(&format!("/admin/plugins/{slug}/settings"))>{r.manifest.name}</a>" · "{r.manifest.version}</h2>
            <p><code>{slug.clone()}</code>" · "{status(l,&r.status)}
                {newer.then(||l.text(" · 可升级"," · Update available"," · 更新あり"," · 可升級"))}</p>
            {owner.then(||view!{
                <form method="post">
                    <input type="hidden" name="slug" value=slug.clone()/>
                    <button name="action" value=if active{"deactivate"}else{"activate"}>{label}</button>
                    <button name="action" value="upgrade">{l.text("同步清单","Sync manifest","定義を同期","同步清單")}</button>
                    <button name="action" value="delete" disabled=active>{l.text("删除","Delete","削除","刪除")}</button>
                </form>
            })}
            <details><summary>{l.text("编辑设置","Edit settings","設定の編集","編輯設定")}</summary>
                <form method="post">
                    <input type="hidden" name="slug" value=slug/>
                    <label>"JSON"<textarea name="settings" rows="6" required>{textarea_value(&settings)}</textarea></label>
                    <button name="action" value="patch">{l.text("保存更改","Save changes","保存","儲存變更")}</button>
                </form>
            </details>
        </article>
    }
}

fn notice(l: Lang) -> &'static str {
    l.text(
        "仅模拟管理合成清单。不联网、不加载代码，也不生成订阅源。",
        "Offline sample manifests only. No downloads, code execution or live feeds.",
        "模擬管理専用です。通信、コード実行、フィード配信は行いません。",
        "僅模擬管理合成清單。不連網、不載入程式碼，也不產生訂閱源。",
    )
}

impl Page<'_> {
    pub fn plugins(self, p: Panel) -> String {
        let l = self.lang;
        let heading = l.text("插件管理", "Plugins", "プラグイン管理", "外掛管理");
        let html=view!{
            <section class="manager">
                <h1>{heading}</h1><p>{notice(l)}</p>
                {(!p.failed.is_empty()).then(||view!{<p role="alert">{l.text("未完成","Failed","失敗","未完成")}" · "{p.failed.join(", ")}</p>})}
                <form method="get">
                    <label>{l.text("搜索","Search","検索","搜尋")}<input name="search" type="search" value=p.search.clone()/></label>
                    <select name="status" aria-label=l.text("状态","Status","状態","狀態")>
                        <option value="">{l.text("全部","All","すべて","全部")}</option>
                        {["installed","active","inactive","error"].map(|s|view!{<option value=s selected=p.status==s>{status(l,s)}</option>})}
                    </select>
                    <button>{l.text("筛选","Filter","絞り込み","篩選")}</button>
                </form>
                <form method="post"><button name="action" value="scan">{l.text("扫描合成清单","Scan sample manifests","サンプルを検出","掃描合成清單")}</button></form>
                {p.owner.then(||packages(l,&p))}
                {p.rows.is_empty().then(||view!{<p>{l.text("没有匹配的插件","No matching plugins","該当なし","沒有符合的外掛")}</p>})}
                {p.rows.into_iter().map(|row|card(l,row,p.owner)).collect_view()}
            </section>
        }.to_html();
        self.document(PATH, heading, Scope::Admin, html)
    }

    pub fn plugin_host(self, slug: &str, tail: &str, settings: Option<String>) -> String {
        let l = self.lang;
        let heading = l.text("插件页面", "Plugin page", "プラグイン画面", "外掛頁面");
        let path = format!(
            "/admin/plugins/{slug}{}",
            if tail.is_empty() {
                String::new()
            } else {
                format!("/{tail}")
            }
        );
        let html=view!{
            <section class="manager"><a href=l.path(PATH)>{l.text("返回插件列表","Back to plugins","一覧に戻る","回到外掛清單")}</a>
                <h1>{heading}" · "{slug.to_owned()}</h1><p>{notice(l)}</p>
                {if tail.is_empty(){
                    view!{<p>{l.text("未指定子路径","No subpath specified","サブパス未指定","未指定子路徑")}</p>}.into_any()
                }else if let Some(json)=settings{
                    view!{<article class="sheet"><a href=format!("/api{path}") target="_blank" rel="noopener noreferrer">{l.text("在新标签打开设置","Open settings in a new tab","別タブで設定を表示","在新分頁開啟設定")}</a>
                        <pre>{json}</pre></article>}.into_any()
                }else{
                    view!{<p>{l.text("子页面不可用","Subpage unavailable","サブページを表示できません","子頁面無法使用")}</p>}.into_any()
                }}
            </section>
        }.to_html();
        self.document(&path, heading, Scope::Admin, html)
    }

    pub fn plugin_feed(self, p: Option<Plugin>) -> String {
        let l = self.lang;
        let heading = l.text(
            "留言簿 RSS 设置",
            "Guestbook RSS settings",
            "ゲストブック RSS 設定",
            "留言簿 RSS 設定",
        );
        let html=view!{
            <section class="manager"><a href=l.path(PATH)>{l.text("返回插件列表","Back to plugins","一覧に戻る","回到外掛清單")}</a>
            <h1>{heading}</h1><p>{notice(l)}</p>
            {if let Some(p)=p{
                let text=|k:&str|p.settings.get(k).and_then(|v|v.as_str()).unwrap_or_default().to_owned();
                view!{
                    <form method="post" class="sheet">
                        <p>"Guestbook RSS · "{p.manifest.version}</p>
                        <label>{l.text("标题","Title","タイトル","標題")}<input name="feed_title" required value=text("feed_title")/></label>
                        <label>{l.text("描述","Description","説明","描述")}<textarea name="feed_description">{textarea_value(&text("feed_description"))}</textarea></label>
                        <label>{l.text("条目数","Item limit","最大件数","項目數")}<input type="number" name="max_items" min="1" max="200" required value=p.settings.get("max_items").and_then(|v|v.as_u64()).unwrap_or(50)/></label>
                        <label>{l.text("语言","Language","言語","語言")}<select name="language">
                            {["zh-CN","zh-TW","en-US","ja-JP"].map(|code|view!{<option value=code selected=text("language")==code>{code}</option>})}
                        </select></label>
                        <label><input type="checkbox" name="include_author_email" checked=p.settings.get("include_author_email").and_then(|v|v.as_bool()).unwrap_or(false)/>
                            {l.text("包含作者邮箱","Include author email","メールを含める","包含作者信箱")}</label>
                        <button>{l.text("保存设置","Save settings","設定を保存","儲存設定")}</button>
                    </form>
                }.into_any()
            }else{
                view!{<p>{l.text("请先扫描清单","Scan the manifests first","まずサンプルを検出してください","請先掃描清單")}</p>}.into_any()
            }}
            </section>
        }.to_html();
        self.document(RSS, heading, Scope::Admin, html)
    }
}
