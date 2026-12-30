<p align="center">
  <img src="crates/web/assets/rosetta.png" width="84" height="84" alt="Rosetta">
</p>

<h1 align="center">Rosetta</h1>

<p align="center">用 Rust 写作、发布和管理博客。一个可执行文件，自带网站、后台和编辑器。</p>

<p align="center">
  <a href="https://github.com/Choyeon/Rosetta/releases/latest">下载最新版</a> ·
  <a href="deploy/README.md">部署与回滚</a> ·
  <a href="https://github.com/Choyeon/Rosetta/actions/workflows/ci.yml">构建与测试</a>
</p>

## 开始写作

从 [Releases](https://github.com/Choyeon/Rosetta/releases) 下载对应的 x86-64 压缩包和 `SHA256SUMS`。校验后解压到一个可写目录。运行时只需要其中的可执行文件，默认使用 SQLite。样式、图标和 WebAssembly 编辑器都已嵌入。

| 平台 | 压缩包 | 在解压目录运行 |
| --- | --- | --- |
| Linux x86-64 | `rosetta-v3.0.0-x86_64-linux-musl.tar.gz` | `./rosetta` |
| Windows x86-64 | `rosetta-v3.0.0-x86_64-windows.zip` | `.\rosetta.exe` |

1. 在本机打开 [安装页面](http://127.0.0.1:8000/setup)，填写站名、管理员用户名和至少 12 个字符的密码。
2. 登录后打开 [新建文章](http://127.0.0.1:8000/admin/posts/new)，写下标题和正文。文章地址可使用小写英文字母、数字和分隔用的短横线。
3. 保存草稿、预览或发布。按 Ctrl+C 停机。下次从同一个工作目录启动，默认数据保存在 `data/rosetta.db`，重启后需要重新登录。

**准备对外开放时**，请先阅读[部署手册](deploy/README.md)。首次安装应在本机或 SSH 隧道中完成。不要把未初始化的站点暴露到公网。

## 可以做什么

| 场景 | 功能 |
| --- | --- |
| 写作 | Markdown、浏览器本地草稿、服务端草稿、定时发布、修订历史和回收站 |
| 阅读 | 服务端渲染、分类、标签、系列、归档、相关文章、RSS 和站点地图 |
| 运营 | 多用户角色、评论审核、收藏、点赞、媒体库、图库和独立页面 |
| 语言 | 简体中文使用根路径，英语、日语和繁体中文分别使用 `/en`、`/ja` 和 `/zh_Hant`。文章保留作者原文 |
| 存储 | 单进程运行，支持 SQLite 文件和独立 PostgreSQL 数据库 |

### 从旧版切换

3.0 使用独立的 Rust 数据结构。**从 2.x 切换需要新库**。旧站的数据库、安装标记、会话、环境配置和媒体目录不能直接复用。需要保留旧内容时，先独立备份和验证迁移方案。早期 Rust 预览库会在启动时尝试升级，回退必须恢复对应版本的数据库备份。

本版适合单实例博客。会话和部分缓存保存在进程内。默认发行包没有接入邮件找回、Webhook 外发、远程插件市场或动态插件执行。壁纸、访客明细、迁移演练及部分诊断接口仅有离线或模拟能力。登录和部分写操作按直接连接方限流，反向代理后的访问者可能共用限额。

## 从源码构建

使用 Rust stable（2024 edition，已用 1.100.0 构建）、Cargo 和本机 C 工具链。浏览器绑定版本须与锁文件一致。

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131 --locked
```

| 环境 | 构建命令 | 输出 |
| --- | --- | --- |
| Linux | `sh scripts/build-release.sh` | `target/release/rosetta` |
| Windows PowerShell | `.\scripts\build-release.ps1` | `target\release\rosetta.exe` |

脚本先构建编辑器，再把生成的资源编入服务端。日常开发可以直接执行 `cargo run --locked`，尚未生成编辑器资源时使用原生 HTML 表单。

### 验证

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy -p rosetta-browser --target wasm32-unknown-unknown --locked -- -D warnings
cargo test --workspace --all-features --locked
```

Linux 下使用普通用户运行 `bash scripts/test-postgres.sh`，需要 PostgreSQL 13+ 的 `initdb`、`pg_ctl`、`psql` 和 OpenSSL。脚本会在本机临时目录新建独立集群、执行默认跳过的测试并停机清理。发布构建后运行 `bash scripts/smoke.sh target/release/rosetta`，验证空站安装、生产重启、静态资源与正常停机。

## 源码导航

| 目录 | 用途 |
| --- | --- |
| [server](crates/server) | Axum HTTP 服务、后台操作、读缓存和启动配置 |
| [web](crates/web) · [browser](crates/browser) | Leptos 服务端页面、静态资源与 WASM 编辑器 |
| [database](crates/database) | SQLx 查询、双库迁移和存储测试 |
| [auth](crates/auth) · [shared](crates/shared) | 认证、会话及跨端通用逻辑 |
| [deploy](deploy) · [scripts](scripts) | 服务配置、上线检查、构建与回归脚本 |
