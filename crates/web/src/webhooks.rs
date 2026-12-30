//! Localized, server-rendered webhook management. No scripts or target links.
use super::*;
use crate::activities::pager;
use rosetta_database::webhooks::{Delivery, Endpoint};

pub const PATH: &str = "/admin/system/webhooks";
pub const PROVIDERS: [&str; 4] = ["generic", "github", "feishu", "email"];

pub fn url(l: Lang, endpoint: Option<i64>, page: i64) -> String {
    let base = l.path(PATH);
    match endpoint {
        Some(id) => format!("{base}?endpoint={id}&page={page}"),
        None => format!("{base}?page={page}"),
    }
}

pub enum Content {
    Endpoints(Vec<Endpoint>),
    History(Endpoint, Vec<Delivery>),
}

pub struct Panel {
    pub content: Content,
    pub page: i64,
    pub pages: i64,
    pub total: i64,
    pub invalid: bool,
    pub events: &'static [(&'static str, &'static str)],
}

fn editor(
    l: Lang,
    row: Option<&Endpoint>,
    events: &'static [(&'static str, &'static str)],
) -> impl IntoView + use<> {
    let signed = row.is_some_and(|e| e.has_secret);
    view! {
        <form class="sheet" method="post" autocomplete="off">
            {row.map(|e|view!{<input type="hidden" name="id" value=e.id/>})}
            <label>{l.text("名称","Name","名前","名稱")}
                <input name="name" required maxlength="100" value=row.map(|e|e.name.clone()).unwrap_or_default()/>
            </label>
            <label>{l.text("示例地址","Example URL","サンプル URL","範例網址")}
                <input name="url" type="url" required maxlength="500" placeholder="https://receiver.test/hook" value=row.map(|e|e.url.clone()).unwrap_or_default()/>
            </label>
            <label>{l.text("服务类型","Provider","プロバイダー","服務類型")}
                <select name="provider">{PROVIDERS.map(|p|view!{
                    <option value=p selected=row.is_some_and(|e|e.provider==p)>{p}</option>
                }).collect_view()}</select>
            </label>
            <fieldset><legend>{l.text("订阅事件","Subscribed events","購読するイベント","訂閱事件")}</legend>
            {events.iter().map(|&(k,desc)|view!{
                <label><input type="checkbox" name=format!("event.{k}") checked=row.is_some_and(|e|e.events.0.iter().any(|v|v==k))/>
                    {k}{if l==Lang::Zh{format!(" · {desc}")}else{String::new()}}
                </label>
            }).collect_view()}</fieldset>
            <label>{l.text("新模拟密钥，留空保持原值","New test key, leave blank to keep","テスト鍵を変更する場合のみ入力","新模擬金鑰，留空保留原值")}
                <input type="password" name="secret" maxlength="100" autocomplete="new-password"/>
            </label>
            {signed.then(||view!{<label><input type="checkbox" name="clear"/>{l.text("清除密钥","Clear key","鍵を消去","清除金鑰")}</label>})}
            <label><input type="checkbox" name="active" checked=row.is_none_or(|e|e.active)/>{l.text("启用","Active","有効","啟用")}</label>
            <button name="action" value="save">{l.text("保存","Save","保存","儲存")}</button>
        </form>
    }
}

fn card(
    l: Lang,
    row: &Endpoint,
    events: &'static [(&'static str, &'static str)],
) -> impl IntoView + use<> {
    let id = row.id;
    let history = url(l, Some(id), 1);
    view! {
        <article class="sheet">
            <h2>{row.name.clone()}</h2>
            <p>{row.provider.clone()}" · "{if row.active{l.text("已启用","Active","有効","已啟用")}else{l.text("已停用","Paused","停止中","已停用")}}
                " · "{if row.has_secret{l.text("已配置密钥","Key configured","鍵あり","已設定金鑰")}else{l.text("无密钥","No key","鍵なし","無金鑰")}}</p>
            <p><code>{row.url.clone()}</code></p>
            <p>{row.events.0.join(" · ")}</p>
            <p>{l.text("最近尝试","Last attempt","最終試行","最近嘗試")}" "{row.last_triggered_at.clone().unwrap_or_else(||"—".into())}</p>
            <nav><a href=history>{l.text("投递记录","Delivery history","配信履歴","投遞紀錄")}</a></nav>
            <form method="post">
                <input type="hidden" name="id" value=id/>
                <button name="action" value="toggle">{if row.active{l.text("停用","Pause","停止","停用")}else{l.text("启用","Enable","有効化","啟用")}}</button>
                <button name="action" value="test">{l.text("模拟测试","Run test","テスト実行","模擬測試")}</button>
            </form>
            {row.active.then(||view!{
                <form method="post">
                    <input type="hidden" name="id" value=id/>
                    <label>{l.text("订阅事件","Subscribed event","購読イベント","訂閱事件")}
                        <select name="event">{row.events.0.iter().map(|name|view!{
                            <option value=name.clone()>{name.clone()}</option>
                        }).collect_view()}</select>
                    </label>
                    <button name="action" value="simulate">{l.text("模拟事件","Simulate event","イベントを模擬","模擬事件")}</button>
                </form>
            })}
            <details><summary>{l.text("编辑","Edit","編集","編輯")}</summary>{editor(l,Some(row),events)}</details>
            <details><summary>{l.text("轮换密钥","Rotate key","鍵を更新","輪換金鑰")}</summary>
                <form method="post" action=format!("/api/webhooks/{id}/regenerate-secret") target="_blank">
                    <label><input type="checkbox" name="confirm" required/>{l.text("替换旧密钥，新密钥仅在新标签页显示一次。","Replace the old key. The new key appears once in a new tab.","古い鍵を置き換えます。新しい鍵は別タブに一度だけ表示されます。","取代舊金鑰，新金鑰僅在新分頁顯示一次。")}</label>
                    <button>{l.text("确认轮换","Confirm rotation","更新する","確認輪換")}</button>
                </form>
            </details>
            <details><summary>{l.text("删除","Delete","削除","刪除")}</summary>
                <form method="post">
                    <input type="hidden" name="id" value=id/>
                    <label><input type="checkbox" name="confirm" required/>{l.text("同时删除所有投递记录","Also delete all delivery records","すべての履歴も削除します","一併刪除所有投遞紀錄")}</label>
                    <button name="action" value="delete">{l.text("确认删除","Confirm deletion","削除する","確認刪除")}</button>
                </form>
            </details>
        </article>
    }
}

fn delivery(l: Lang, row: &Delivery) -> impl IntoView + use<> {
    view! {
        <article class="sheet">
            <h3>{row.event_type.clone()}" · "{row.status_code.map_or_else(||"—".into(),|v|v.to_string())}</h3>
            <p>{row.delivered_at.clone()}" · "{if row.error.is_some(){l.text("模拟失败","Simulation failed","模擬配信失敗","模擬失敗")}else{l.text("模拟成功","Simulation succeeded","模擬配信成功","模擬成功")}}</p>
            <form method="post">
                <input type="hidden" name="id" value=row.id/>
                <button name="action" value="retry">{l.text("重试","Retry","再試行","重試")}</button>
            </form>
        </article>
    }
}

impl Page<'_> {
    pub fn webhooks(self, panel: Panel) -> String {
        let l = self.lang;
        let heading = l.text("Webhook 管理", "Webhooks", "Webhook 管理", "Webhook 管理");
        let endpoint = match &panel.content {
            Content::History(e, _) => Some(e.id),
            _ => None,
        };
        let html=view!{
            <section class="manager">
                <h1>{heading}</h1>
                <p>{l.text("仅限离线模拟，不发送网络请求。请使用示例域名和虚构密钥。","Offline simulation only. Use example domains and dummy keys. No network requests are sent.","オフラインの模擬配信です。例示用ドメインとダミー鍵を使用してください。通信は行いません。","僅限離線模擬，不傳送網路請求。請使用範例網域和虛構金鑰。")}</p>
                <p>{l.text("模拟成功","Simulate success","成功例","模擬成功")}" · "<code>"receiver.test"</code>"　"{l.text("模拟失败","Simulate failure","失敗例","模擬失敗")}" · "<code>"failure.test"</code></p>
                {panel.invalid.then(||view!{<p class="error" role="alert">{l.text("请检查示例地址、事件、密钥和确认选项。","Check the example URL, events, key and confirmation.","サンプル URL、イベント、鍵、確認欄を確認してください。","請檢查範例網址、事件、金鑰及確認選項。")}</p>})}
                {match &panel.content{
                    Content::Endpoints(rows)=>view!{
                        <details class="note-editor" open=rows.is_empty()><summary>{l.text("新增 Webhook","New webhook","Webhook を追加","新增 Webhook")}</summary>
                            {editor(l,None,panel.events)}</details>
                        {rows.iter().map(|e|card(l,e,panel.events)).collect_view()}
                    }.into_any(),
                    Content::History(ep,rows)=>view!{
                        <a href=l.path(PATH)>{l.text("返回列表","Back to endpoints","一覧に戻る","返回清單")}</a>
                        <h2>{l.text("投递记录","Delivery history","配信履歴","投遞紀錄")}" · "{ep.name.clone()}</h2>
                        {rows.iter().map(|d|delivery(l,d)).collect_view()}
                    }.into_any(),
                }}
                <p>{l.text("总数","Total","合計","總數")}" "{panel.total}</p>
                {pager(l,panel.page,panel.pages,|p|url(l,endpoint,p))}
            </section>
        }.to_html();
        self.document(PATH, heading, Scope::Admin, html)
    }
}
