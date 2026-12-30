//! This catalogue is compiled in. Neither endpoint resolves names on disk.
use super::*;

pub const PATH: &str = "/admin/docs";

pub struct Entry {
    pub slug: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub body: &'static str,
}

pub const CATALOG: &[Entry] = &[
    Entry {
        slug: "index",
        title: "开发文档首页",
        category: "概览",
        description: "按任务选择接口、主题或插件示例。",
        body: "这些短篇示例使用虚构的站点和扩展。\n\n## 从这里开始\n\n1. 在 REST API 参考中查看目录的响应结构。\n2. 在主题教程中限定样式的生效范围。\n3. 在插件教程中验证事件处理流程。\n\n示例不需要令牌，也不会连接外部服务。",
    },
    Entry {
        slug: "rest-api",
        title: "REST API 参考",
        category: "接口",
        description: "读取公开目录，再按标识获取单篇内容。",
        body: "## 列出文档\n\n调用 `GET /api/docs/list`。按 `data.items` 的顺序显示标题，只为 `available` 为真的条目创建链接。\n\n## 读取条目\n\n例如 `GET /api/docs/theme-tutorial`。成功时从 `data.markdown` 读取正文，渲染后清理 HTML。遇到 404 时返回目录。标识格式有误时返回 422。",
    },
    Entry {
        slug: "theme-tutorial",
        title: "主题开发教程",
        category: "教程",
        description: "为示例主题编写带作用域的样式。",
        body: "## 选择作用域\n\n假设预览容器带有 `data-theme=\"paper-demo\"`。在每条选择器前加上这一条件。\n\n```css\n[data-theme=\"paper-demo\"] article { line-height: 1.7; }\n```\n\n## 验证\n\n并排放置两个内容相同的容器，只有带标记的容器应当改变行高。移除标记后，两者应恢复一致。",
    },
    Entry {
        slug: "plugin-tutorial",
        title: "插件开发教程",
        category: "教程",
        description: "用合成事件检查处理函数的边界。",
        body: "## 准备事件\n\n给本地测试函数传入一个示例事件。\n\n```json\n{\"name\":\"post.published\",\"slug\":\"demo\"}\n```\n\n## 检查结果\n\n只在事件名匹配且 slug 非空时记录一次发布。重复发送同一个示例，验证去重逻辑。再换成未订阅的事件名，确认计数不变。",
    },
];

impl Entry {
    pub fn markdown(&self) -> String {
        format!("# {}\n\n{}\n", self.title, self.body)
    }

    fn path(&self) -> String {
        format!("{PATH}/{}", self.slug)
    }
}

impl Page<'_> {
    pub fn documentation(self, doc: &Entry) -> String {
        let l = self.lang;
        let title = l.text("开发文档", "Developer guides", "開発ガイド", "開發文件");
        let menu = CATALOG.iter().map(|item| view! {
            <li>
                <a href=l.path(&item.path()) aria-current=(item.slug == doc.slug).then_some("page")>{item.title}</a>
                <span class="meta">{item.description}</span>
            </li>
        }).collect_view();
        let content = view! {
            <section class="manager">
                <nav class="sections">
                    <a href=l.path("/admin")>{l.text("后台","Dashboard","管理画面","後台")}</a>
                    <a href=l.path(PATH)>{title}</a>
                </nav>
                <p class="meta">{l.text("内嵌示例 · 简体中文", "Embedded examples · Simplified Chinese", "埋め込みサンプル · 簡体字中国語", "內嵌範例 · 簡體中文")}</p>
                <nav aria-label=title lang="zh-CN"><ul>{menu}</ul></nav>
                <article lang="zh-CN" inner_html=markdown(&doc.markdown())></article>
            </section>
        }.to_html();
        self.document(&doc.path(), doc.title, Scope::Admin, content)
    }
}
