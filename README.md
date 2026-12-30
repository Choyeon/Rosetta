<p align="center">
  <img src="crates/web/assets/rosetta.png" width="96" height="96" alt="Rosetta logo">
</p>

<h1 align="center">Rosetta</h1>

<p align="center">
  <strong>用 Rust 写作、发布和运营自己的博客。</strong><br>
  单文件部署，内置站点前台、管理后台和 Markdown 编辑器。
</p>

<p align="center">
  <a href="https://github.com/Choyeon/Rosetta/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/Choyeon/Rosetta?style=flat-square&amp;label=release&amp;color=036d9e"></a>
  <a href="https://github.com/Choyeon/Rosetta/actions/workflows/ci.yml"><img alt="CI status" src="https://github.com/Choyeon/Rosetta/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="Cargo.toml"><img alt="Rust edition 2024" src="https://img.shields.io/badge/Rust-2024-b95432?style=flat-square&amp;logo=rust"></a>
  <a href="crates/database"><img alt="SQLite and PostgreSQL" src="https://img.shields.io/badge/SQLite%20%2B%20PostgreSQL-285471?style=flat-square"></a>
</p>

<p align="center">
  <a href="#快速开始"><strong>快速开始</strong></a> ·
  <a href="#功能"><strong>功能</strong></a> ·
  <a href="#部署"><strong>部署</strong></a> ·
  <a href="#从源码构建">从源码构建</a> ·
  <a href="deploy/README.md">部署手册</a> ·
  <a href="https://github.com/Choyeon/Rosetta/issues">反馈问题</a>
</p>

![Rosetta 示例站点「山海手记」的桌面首页与手机深色阅读页](docs/rosetta-preview.webp)

## Rosetta 是什么

Rosetta 是一个面向自托管场景的博客系统。下载发行包即可启动，默认使用 SQLite，不需要额外部署数据库服务。需要更大规模或独立数据库时，也可以切换到 PostgreSQL。

站点页面由服务端渲染，编辑器以 WebAssembly 资源加载。前台、管理后台、数据访问和认证逻辑都位于同一个 Rust Cargo 工作区中。

## 功能

| 场景 | 能力 |
| --- | --- |
| **写作** | Markdown 编辑器、实时预览、浏览器本地草稿、服务端草稿和文章封面 |
| **发布** | 定时发布、文章系列、分类、标签、修订历史、回收站和批量操作 |
| **阅读** | 服务端渲染、归档、相关文章、作者页、RSS 和站点地图 |
| **互动** | 评论、嵌套回复、访客评论、评论审核、点赞、收藏和留言板 |
| **管理** | 多用户角色、独立页面、媒体库、图库、用户资料、通知和站点设置 |
| **多语言** | 简体中文、English、日本語和繁體中文界面，正文保留作者原文 |

### 页面语言

| 语言 | 入口 |
| --- | --- |
| 简体中文 | / |
| English | /en |
| 日本語 | /ja |
| 繁體中文 | /zh_Hant |

## 快速开始

### 方式一 下载发行包

前往 [GitHub Releases](https://github.com/Choyeon/Rosetta/releases) 下载适合系统的压缩包。解压到可写目录后，在解压目录启动程序。运行发行包不需要安装 Rust。

| 系统 | 启动命令 |
| --- | --- |
| Linux x86-64 | <code>./rosetta</code> |
| Windows x86-64 | <code>.\rosetta.exe</code> |

发行页提供 <code>SHA256SUMS</code>。在解压前完成校验，Linux 可以执行以下命令。

~~~sh
sha256sum --ignore-missing --check SHA256SUMS
~~~

### 方式二 从源码运行

准备 Rust stable 和本机 C 工具链后，在仓库根目录执行。

~~~sh
cargo run --locked
~~~

程序默认监听 <code>127.0.0.1:8000</code>，首次启动会在当前目录创建 <code>data/rosetta.db</code>。
首次生成浏览器端编辑器资源前，页面会使用原生 HTML 表单。

### 完成首次安装

1. 打开 [http://127.0.0.1:8000/setup](http://127.0.0.1:8000/setup)。
2. 设置站点名称、管理员用户名和至少 12 个字符的密码。
3. 登录后台，进入文章编辑器，保存草稿或发布第一篇文章。

完成安装后，返回 [博客首页](http://127.0.0.1:8000/) 查看文章。再次启动时请使用相同的工作目录，按 <kbd>Ctrl+C</kbd> 可以正常停止服务。

> [!IMPORTANT]
> 首次安装建议只通过本机或 SSH 隧道访问。准备公开访问时，请先阅读[部署手册](deploy/README.md)，配置 HTTPS、服务自启动和数据备份。

## 配置

开发环境可以直接使用默认值。生产环境建议复制 [deploy/rosetta.env.example](deploy/rosetta.env.example)，保存为权限受限的环境文件，并按实际站点修改。

| 变量 | 作用 | 示例 |
| --- | --- | --- |
| <code>ROSETTA_PRODUCTION</code> | 启用生产启动检查 | <code>true</code> |
| <code>ROSETTA_BIND</code> | 监听地址 | <code>127.0.0.1:18080</code> |
| <code>ROSETTA_SITE_URL</code> | 站点公开来源 | <code>https://blog.example.org</code> |
| <code>ROSETTA_DATABASE_URL</code> | SQLite 或 PostgreSQL 连接地址 | <code>sqlite:///var/lib/rosetta/rosetta.db</code> |
| <code>ROSETTA_COMMENT_ALLOW_GUEST</code> | 是否允许未登录访客评论 | <code>false</code> |
| <code>ROSETTA_COMMENT_REQUIRE_APPROVAL</code> | 是否要求评论审核 | <code>true</code> |

评论功能还支持嵌套回复、反垃圾限制、验证码和长度限制。完整示例见 [deploy/rosetta.env.example](deploy/rosetta.env.example)。

## 部署

Rosetta 适合单进程部署。SQLite 适合个人站点，PostgreSQL 适合需要独立数据库服务的部署方式。服务端会在生产模式下校验 HTTPS 来源和已完成的站点安装。

| 目标 | 入口 |
| --- | --- |
| Linux + systemd | [deploy/README.md](deploy/README.md) · [deploy/rosetta.service](deploy/rosetta.service) |
| Nginx 反向代理 | [deploy/nginx-location.conf](deploy/nginx-location.conf) |
| 环境变量模板 | [deploy/rosetta.env.example](deploy/rosetta.env.example) |
| 上线检查 | [deploy/check.sh](deploy/check.sh) |

### 运行状态接口

~~~text
GET /api/v1/system/health
GET /api/v1/system/ready
~~~

<code>health</code> 只检查进程是否可以响应。<code>ready</code> 会检查站点安装状态和数据库读取能力。部署完成后，先检查回环地址，再检查经过 HTTPS 反向代理的公开地址。

## 从源码构建

### 准备工具链

~~~sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131 --locked
~~~

### 构建发行程序

构建脚本会先编译浏览器端编辑器，再生成包含编辑器资源的服务端程序。

| 环境 | 命令 | 输出 |
| --- | --- | --- |
| Linux | <code>sh scripts/build-release.sh</code> | <code>target/release/rosetta</code> |
| Windows PowerShell | <code>.\scripts\build-release.ps1</code> | <code>target\release\rosetta.exe</code> |

### 运行验证

~~~sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy -p rosetta-browser --target wasm32-unknown-unknown --locked -- -D warnings
cargo test --workspace --all-features --locked --no-fail-fast -- --test-threads=2
~~~

Linux 和 CI 还会执行 PostgreSQL 隔离测试与发行包冒烟测试。

~~~sh
bash scripts/test-postgres.sh
bash scripts/smoke.sh target/release/rosetta
~~~

## 项目结构

| 目录 | 职责 |
| --- | --- |
| [crates/server](crates/server) | Axum HTTP 路由、后台操作、启动配置、缓存和 API |
| [crates/web](crates/web) | Leptos 服务端页面、样式和内嵌静态资源 |
| [crates/browser](crates/browser) | WebAssembly Markdown 编辑器 |
| [crates/database](crates/database) | SQLx 查询、SQLite 与 PostgreSQL 迁移、存储测试 |
| [crates/auth](crates/auth) | 密码哈希和会话相关逻辑 |
| [crates/shared](crates/shared) | 服务端与浏览器端共享的数据结构 |
| [deploy](deploy) | systemd、Nginx、环境变量和上线检查模板 |
| [scripts](scripts) | 构建、数据库验证和冒烟测试脚本 |

## 参与贡献

欢迎通过 [Issues](https://github.com/Choyeon/Rosetta/issues) 反馈问题和提出改进建议，也欢迎提交 Pull Request。

提交前请确认格式检查、Clippy、工作区测试和相关部署文档都已通过。数据库相关改动需要同时覆盖 SQLite 与 PostgreSQL，并在隔离的临时数据上验证。

## 相关链接

- [最新发行版](https://github.com/Choyeon/Rosetta/releases)
- [部署手册](deploy/README.md)
- [CI 工作流](.github/workflows/ci.yml)
- [问题反馈](https://github.com/Choyeon/Rosetta/issues)
