# Rosetta 3 单机部署

适用于 Linux x86-64、systemd 和已有 HTTPS 站点。示例采用独立 SQLite 文件和 Nginx。若由面板管理反向代理，在面板里修改该站点的上游，保留原有证书、续期和跳转配置。Windows 压缩包可按根目录 README 在本机使用。

## 1. 确认版本和回退点

- 确认目标域名、架构、站点目录、当前服务、反代上游和 18080 端口归属。若路径或端口已占用，另选独立目录或空闲端口，并同步更新下文配置。
- 先在站点目录外保存受限的回退副本，包含旧服务定义、程序、反向代理配置和一致的数据库备份。记录原服务启停方式，确认可以恢复。
- 2.x 切换到 3.0 时使用独立空库。不要复用旧站环境文件或把旧库交给新程序。新站可与旧站并行验证，安装前不要修改公网流量。

从 [v3.0.0](https://github.com/Choyeon/Rosetta/releases/tag/v3.0.0) 获取 Linux 压缩包和 `SHA256SUMS`。在空目录执行以下命令，核对发布页上列出的摘要。

```sh
set -eu
test "$(uname -sm)" = "Linux x86_64"
archive=rosetta-v3.0.0-x86_64-linux-musl.tar.gz
grep -F "  $archive" SHA256SUMS | sha256sum --check -
tar -xzf "$archive"
cd rosetta-v3.0.0-x86_64-linux-musl
bash scripts/smoke.sh ./rosetta
```

冒烟脚本需 Bash、curl、OpenSSL 和常用 GNU 工具。它在临时库验证安装、就绪状态、重启和 SIGTERM，退出后清理。使用普通用户执行。

## 2. 安装到独立目录

以下示例假定路径和同名服务未被使用。已有同名用户时先确认归属。若需要升级，在备份完成并停止已有 Rust 实例后再切换 `current`，记录原链接。不要覆盖其他站点。

```sh
sudo useradd --system --home-dir /var/lib/rosetta --shell /usr/sbin/nologin rosetta
sudo install -d -m 0755 /opt/rosetta/releases/v3.0.0
sudo install -m 0755 rosetta /opt/rosetta/releases/v3.0.0/rosetta
sudo ln -s /opt/rosetta/releases/v3.0.0 /opt/rosetta/current
sudo install -d -o rosetta -g rosetta -m 0700 /var/lib/rosetta
sudo install -d -m 0700 /etc/rosetta
sudo install -m 0600 deploy/rosetta.env.example /etc/rosetta/rosetta.env
sudoedit /etc/rosetta/rosetta.env
```

将 `ROSETTA_SITE_URL` 改为公网 HTTPS 来源，只含协议、主机和必要端口。非标准端口必须与浏览器地址一致。程序从进程环境读取配置，systemd 使用上面的 EnvironmentFile。样例仅监听回环，关闭游客评论且要求审核。

| 配置 | 生产含义 |
| --- | --- |
| `ROSETTA_PRODUCTION=true` | 要求显式 HTTPS 来源、数据库地址和已安装的站点。缺库、空库或未完成安装都会拒绝启动 |
| `ROSETTA_BIND=127.0.0.1:18080` | 仅供本机反代和检查脚本访问 |
| `ROSETTA_DATABASE_URL` | 默认样例为 `sqlite:///var/lib/rosetta/rosetta.db`。可改为独立 PostgreSQL 数据库，安装与正式服务必须指向同一库 |
| `ROSETTA_COMMENT_ALLOW_GUEST` · `ROSETTA_COMMENT_REQUIRE_APPROVAL` | 启动时的评论策略，站点后台已保存的设置可能覆盖默认值 |

## 3. 在回环地址完成首次安装

新站先在服务器前台启动一次。以下命令按 SQLite 示例执行，仅在本次安装使用本地来源。若使用 PostgreSQL，请通过受保护的配置注入同一连接，避免将凭据放进命令行、历史记录或工单。

```sh
sudo -u rosetta env ROSETTA_PRODUCTION=false \
  ROSETTA_BIND=127.0.0.1:18080 \
  ROSETTA_SITE_URL=http://127.0.0.1:18080 \
  ROSETTA_DATABASE_URL=sqlite:///var/lib/rosetta/rosetta.db \
  /opt/rosetta/current/rosetta
```

在自己的电脑另开终端，执行 `ssh -N -L 127.0.0.1:18080:127.0.0.1:18080 <已授权主机>`。打开 [安装页面](http://127.0.0.1:18080/setup)，由站长设置管理员和强密码。登录后台，确认注册、评论与站点资料符合预期。默认开放注册，不需要时先关闭。完成后按 Ctrl+C 停止安装进程并关闭隧道。

## 4. 启动并切换流量

```sh
sudo install -m 0644 deploy/rosetta.service /etc/systemd/system/rosetta.service
sudo systemd-analyze verify /etc/systemd/system/rosetta.service
sudo systemctl daemon-reload
sudo systemctl enable --now rosetta.service
sudo systemctl is-active rosetta.service
sh deploy/check.sh http://127.0.0.1:18080
```

- 健康接口 `GET /api/v1/system/health` 仅检查进程。就绪接口 `GET /api/v1/system/ready` 要求已安装且能在两秒内读取站点记录，失败返回 503。它不验证磁盘剩余空间、数据库可写性或外部依赖。
- 在目标 HTTPS 虚拟主机内参考 [nginx-location.conf](nginx-location.conf) 合并路由。页面、API、媒体和资源都指向同一上游。移除旧站冲突的 location 和缓存，保留证书验证与其他站点。不要重复添加 `location /`，不要改写浏览器 Origin。
- 若由系统 Nginx 直接管理，运行 `sudo nginx -t && sudo systemctl reload nginx`。面板托管时使用其自带的检查和重载流程。再运行 `sh deploy/check.sh https://你的域名`，从外网复核相同地址。
- 验证登录、保存和重新打开草稿、发布与撤下测试文章、退出登录。重启服务并再次验证就绪、数据和资源，确认测试文章已清理。检查脚本假定新站启用了 RSS 和 sitemap。若主动关闭这两项，请分别核对预期行为。
- 通过后才停用旧站专属服务，核实没有流量和其他依赖，再清理旧版本目录、容器、定时任务和遗留反代。保留回退副本。不要清理共享数据库、证书、系统运行时或其他应用。

## 5. 备份和回滚

SQLite 应先停机，使用 SQLite 备份接口制作一致副本并在副本上跑 `PRAGMA integrity_check`。不要只复制运行中的主文件。PostgreSQL 使用独立备份并验证可还原。妥善保管环境文件和备份，在升级前记录版本与校验值。

旧站切换失败时，恢复旧服务、反代配置和匹配的数据，检查配置后重载并复验旧站。Rust 预览版数据库可能在启动时自动升级至结构 44。若需降级，先停止新程序并另存新数据，再配套恢复旧数据库和旧程序。严禁手改结构号。恢复备份会丢失备份后的新写入。
