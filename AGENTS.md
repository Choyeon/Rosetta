# Rosetta 3 维护约定

- 在仓库根目录使用 Cargo 工作区和已提交的 `Cargo.lock`。运行方式、依赖与功能范围见 [README](README.md)，生产流程见 [部署手册](deploy/README.md)。
- `crates/server` 负责 HTTP、权限与启动策略，`database` 负责 SQLite 与 PostgreSQL，`web` 渲染 HTML，`browser` 编译编辑器，`auth` 管理口令和会话，`shared` 存放跨端逻辑。保留简体中文、英语、日语及繁体中文的页面和站内链接。
- 数据结构变更需要兼顾两种数据库，登记迁移并覆盖升级、重试、回滚和重启。只在隔离的临时数据上测试。禁止对真实站点或旧版数据库执行用例。
- 保持写请求来源检查、会话隔离、角色权限和跨语言页面一致。定时文章生效前不得公开，撤下后缓存不得继续公开。健康检查与就绪检查分别验证进程和已安装的数据库。
- 修改后运行 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` 和 `cargo test --workspace --all-features --locked`。数据库与发布验证按 README 执行。编辑器或资源变化后重新执行完整发布构建。
- 生成物、数据库、运行日志、主机信息、账户、密钥和个人工作记录均留在本地。提交前检查 `git diff --cached --check` 和实际待提交文件清单。
