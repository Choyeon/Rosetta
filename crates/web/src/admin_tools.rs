use super::*;

pub const CACHE: &str = "/admin/tools/cache";
pub const MIGRATIONS: &str = "/admin/tools/migrations";
pub const MODES: [&str; 5] = ["all", "post_list", "post_detail", "settings", "fragments"];

pub struct Revision {
    pub version: &'static str,
    pub message: &'static str,
    pub parents: &'static [&'static str],
}

pub struct MigrationView {
    pub applied: Vec<&'static Revision>,
    pub pending: Vec<&'static Revision>,
    pub latest: &'static str,
    pub current: &'static str,
}
impl MigrationView {
    pub fn is_latest(&self) -> bool {
        !self.latest.is_empty() && self.current == self.latest && self.pending.is_empty()
    }
}

pub(super) fn nav(l: Lang) -> impl IntoView {
    view! {
        <nav class="sections">
            <a href=l.path(performance::PATH)>{l.text("性能","Performance","パフォーマンス","效能")}</a>
            <a href=l.path(CACHE)>{l.text("缓存","Cache","キャッシュ","快取")}</a>
            <a href=l.path(audit_logs::PATH)>{l.text("操作日志","Audit logs","操作ログ","操作日誌")}</a>
            <a href=l.path(MIGRATIONS)>{l.text("迁移演练","Migration rehearsal","移行演習","遷移演練")}</a>
            <a href=l.path(docs::PATH)>{l.text("文档","Docs","ドキュメント","文件")}</a>
        </nav>
    }
}

impl Page<'_> {
    pub fn migrations(self, v: &MigrationView) -> String {
        let l = self.lang;
        let title = l.text("迁移演练", "Migration rehearsal", "移行演習", "遷移演練");
        let rows = |list: &[&'static Revision]| {
            list.iter()
                .map(|r| view! {<li><code>{r.version}</code><span>{r.message}</span></li>})
                .collect_view()
        };
        let content=view!{
            <section class="manager">
                {nav(l)}
                <h1>{title}</h1>
                <p class="meta">{l.text("仅演示内存中的版本变化。不会执行 Alembic 或修改数据库。","This example runs in memory. It never runs Alembic or modifies a database.","メモリ内の演習です。Alembic の実行やデータベースの変更はありません。","僅示範記憶體中的版本變化。不執行 Alembic 或修改資料庫。")}</p>
                <p>{l.text("当前版本","Current revision","現在の版","目前版本")}" "<code>{v.current}</code>" · "{l.text("最新版本","Latest revision","最新の版","最新版本")}" "<code>{v.latest}</code></p>
                <h2>{l.text("已应用","Applied","適用済み","已套用")}</h2><ul>{rows(&v.applied)}</ul>
                <h2>{l.text("待应用","Pending","未適用","待套用")}</h2><ul>{rows(&v.pending)}</ul>
                {if v.is_latest() {view!{<p role="status">{l.text("已是最新版本","Up to date","最新版です","已是最新版本")}</p>}.into_any()} else {
                    view!{<form method="post" action=l.path(MIGRATIONS)>
                        <label>{l.text("输入 upgrade head 确认演练","Type upgrade head to confirm","upgrade head を入力して確認","輸入 upgrade head 確認演練")}
                            <input name="confirm" required pattern="upgrade head"/>
                        </label>
                        <button>{l.text("模拟升级","Simulate upgrade","更新を試す","模擬升級")}</button>
                    </form>}.into_any()
                }}
            </section>
        }.to_html();
        self.document(MIGRATIONS, title, Scope::Admin, content)
    }

    pub fn cache_tools(self, keys: usize, deleted: Option<usize>) -> String {
        let l = self.lang;
        let title = l.text("缓存管理", "Cache management", "キャッシュ管理", "快取管理");
        let labels = [
            l.text(
                "全部业务缓存",
                "All application caches",
                "すべての業務キャッシュ",
                "全部業務快取",
            ),
            l.text("文章列表", "Post lists", "記事一覧", "文章列表"),
            l.text("文章详情", "Post details", "記事詳細", "文章詳情"),
            l.text(
                "设置相关页面",
                "Settings-dependent pages",
                "設定に依存するページ",
                "設定相關頁面",
            ),
            l.text("页面片段", "Page fragments", "ページ断片", "頁面片段"),
        ];
        let forms=MODES.into_iter().zip(labels).map(|(mode,label)|view!{
            <details>
                <summary>{label}</summary>
                <form method="post" action=l.path(CACHE)>
                    <input type="hidden" name="mode" value=mode/>
                    {if mode=="all" {
                        view!{<label>{l.text("输入「全部清退」确认","Type 全部清退 to confirm","「全部清退」を入力して確認","輸入「全部清退」確認")}
                            <input name="confirm" required pattern="全部清退"/></label>}.into_any()
                    } else {
                        view!{<label><input name="confirm" type="checkbox" required value="flush"/>{l.text("确认清退","Confirm eviction","削除を確認","確認清除")}</label>}.into_any()
                    }}
                    <button>{l.text("刷新缓存","Flush cache","キャッシュを消去","重新整理快取")}</button>
                </form>
            </details>
        }).collect_view();
        let content=view!{
            <section class="manager">
                {nav(l)}
                <h1>{title}</h1>
                <p>{l.text("内存缓存 · 键数","Memory cache · Keys","メモリキャッシュ · キー数","記憶體快取 · 鍵數")}" "<strong>{keys}</strong></p>
                <p class="meta">{l.text("仅统计本实例的页面、站点统计与推荐探索键。保留会话、限流与锁。","Counts pages, site statistics and exploration keys in this instance. Sessions, rate limits and locks are preserved.","このインスタンスのページ・サイト統計・探索キーのみ集計します。セッション・制限・ロックは保持します。","僅統計此實例的頁面、網站統計與推薦探索鍵。保留工作階段、限流與鎖。")}</p>
                {deleted.map(|n| view!{<p role="status">{l.text("已清退","Removed","削除済み","已清除")}" "{n}</p>})}
                <a href=l.path(CACHE)>{l.text("刷新状态","Refresh status","状態を更新","重新整理狀態")}</a>
                {forms}
            </section>
        }.to_html();
        self.document(CACHE, title, Scope::Admin, content)
    }
}
