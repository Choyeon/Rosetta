# Rosetta 3 单机部署

适用于 Linux x86-64、systemd 和已有 HTTPS 站点。示例采用独立 SQLite 文件和 Nginx。若由面板管理反向代理，在面板里修改该站点的上游，保留原有证书、续期和跳转配置。Windows 压缩包可按根目录 README 在本机使用。

## 1. 准备服务器与安装包

- 确认目标域名、架构、站点目录、当前服务、反代上游和 18080 端口归属。若路径或端口已占用，另选独立目录或空闲端口，并同步更新下文配置。
- 在站点目录外备份反向代理配置。若域名已承载其他内容，先记录当前上游和恢复方法。
- 为 Rosetta 准备独立目录和空数据库。在本机完成安装与验证后再开放公网访问。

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

以下命令适用于首次安装。执行前请检查目录、系统用户与服务名称是否空闲。已有同名用户时确认归属，避免重复创建。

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
- 在目标 HTTPS 虚拟主机内参考 [nginx-location.conf](nginx-location.conf) 合并路由。页面、API、媒体和资源都指向同一上游。检查 location 的匹配顺序和缓存策略，保留证书验证与其他站点。不要重复添加 `location /`，不要改写浏览器 Origin。
- 若由系统 Nginx 直接管理，运行 `sudo nginx -t && sudo systemctl reload nginx`。面板托管时使用其自带的检查和重载流程。再运行 `sh deploy/check.sh https://你的域名`，从外网复核相同地址。
- 验证登录、保存和重新打开草稿、发布与撤下测试文章、退出登录。重启服务并再次验证就绪、数据和资源，确认测试文章已清理。检查脚本假定新站启用了 RSS 和 sitemap。若主动关闭这两项，请分别核对预期行为。

## 5. 备份与恢复

SQLite 应先停机，使用 SQLite 备份接口制作一致副本并在副本上跑 `PRAGMA integrity_check`。不要只复制运行中的主文件。PostgreSQL 使用独立备份并验证可还原。妥善保管环境文件和备份，记录备份时间及程序校验值。

如果上线检查失败，恢复备份的反向代理配置，校验后重载并复测。需要还原数据时，先停止服务并另存当前数据，再恢复与备份相匹配的程序和数据库。恢复备份会丢失备份后的新写入。
