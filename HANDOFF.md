# Rosetta 优化交接

## 1. 当前总目标与验收标准

在保留现有功能与业务逻辑的前提下优化前后台 UI 和后端，按相同数据、相同执行条件核实无用代码减少 50% 与性能提升 1000%（吞吐量达到原来 11 倍）的目标，并以功能回归、查询次数、生产构建和浏览器结果验收。

## 2. 已完成改动清单

基线为 `main` 的 `d59a186`。上次对话在交接前中断，本文件根据同一工作区、原对话记录和实测日志恢复。本轮已完成验证，39 个开发和测试文件及本交接文件留在本地工作区，未提交或部署。

### 后端

- `backend/core/extensions.py` 的 `_decode_kv_json`、`PluginManager._merge_settings`、`page_settings`、`get_settings`、`set_settings` 复用默认值合并逻辑，批量读取当前页的配置，保留单条故障隔离与失败降级。
- `backend/api/plugins.py` 的 `list_admin_plugins` 复用当前页的插件和配置。
- `backend/api/gallery.py` 的 `_refresh_photo_counts` 按受影响相册分组计数，联接保留已删空的相册。创建、修改、单删、批删共用，保留缓存清理和事件。
- `backend/services/recommendation.py` 的 `tokenize`、`compute_cosine_similarity`、`jaccard`、`score_similar_posts`、`score_search_docs` 删除重复计算，搜索只保留命中词的字段频次，文档长度仍包含所有词。

### 前端

- `frontend/components/AuthWallpaperShell.vue` 新增登录注册共用的壁纸外壳。保留 `frontend/pages/login.vue`、`frontend/pages/register.vue` 各自的表单、极简主题分支、站点配置开关和登录态初始化顺序。
- `frontend/components/AuthPasswordToggle.vue` 用独立的 `defineModel` 绑定替代上述两页六处重复的显隐按钮，支持键盘与读屏操作。透明复选框由外层显示焦点轮廓。
- `frontend/scripts/gen-lucide-ssr-shim.mjs` 的 `collectImports` 收集具名导入和再导出，重建 `frontend/lib/lucide-svg-icons-all.ts`。同步 `frontend/nuxt.config.ts` 注释与 `frontend/package.json` 的 lint 校验。
- `frontend/assets/css/main.css`、`frontend/components/AppHeader.vue`、`frontend/components/AppFooter.vue`、`frontend/components/PostCard.vue`、`frontend/layouts/default.vue` 改进焦点、导航、长标题换行与窄屏布局。三种卡片的封面缩放只在 `motion-safe` 时生效。
- `frontend/assets/css/admin-ui.css`、`frontend/layouts/admin.vue`、`frontend/components/admin/AdminPageHeader.vue`、`frontend/components/admin/AdminDataTable.vue`、`frontend/components/admin/AdminFilterBar.vue` 改进选中行、键盘焦点、表头、加载状态、日期和触控区域。表格使用 Set 查询选中键。
- `frontend/pages/admin/content/about.vue`、`frontend/pages/admin/system/shortcodes.vue`、`frontend/pages/admin/tools/visits.vue` 调整窄屏输入字号。`frontend/pages/admin/tools/audit-logs.vue`、`frontend/pages/admin/tools/import-export.vue` 调整日期排列和清除按钮。

### 测试

- `tests/test_list_query_budgets.py` 新增插件分页、配置异常及跨相册删除的返回值和查询次数测试。`tests/test_recommendation_utils.py` 覆盖余弦相似度中非共有维度对模长的贡献。
- `tests/test_market_index.py` 用隔离客户端检查路由。`tests/test_retired_palette_family_is_gone.py` 对齐主题主色真实写入点并跳过无关目录。
- `tests/test_api_admin_ui.py`、`tests/test_api_markdown_editor.py`、`tests/test_api_bing_wallpaper.py`、`tests/test_bing_wallpaper_archive.py` 删除重复的 `_task8_setup`、`_task7_setup`、`_task9_setup`、`_bing_setup`，复用 `tests/conftest.py` 的 `client`，不再创建或重写真实安装文件。
- `frontend/tests/unit/adminDataTableSelection.spec.ts` 检查选择键类型和翻页同步。`frontend/tests/unit/authStore.spec.ts` 独立使用 happy-dom 存储。`frontend/tests/unit/inertSettingSwitches.spec.ts`、`frontend/tests/unit/publicUiTokenColors.spec.ts` 检查共用外壳的开关和样式。

## 3. 已运行验证与真实结果

- 前端在 `frontend/` 运行 `pnpm typecheck`、`pnpm lint`、`pnpm test --maxWorkers=4`、`pnpm build`。类型检查及生产构建通过，lint 为 0 错误、7 条 vue/no-v-html 警告。新增组件最初缺少文件头导致 `fileHeaderCoverage.spec.ts` 失败，补齐注释后 191 个文件的 3350 项测试全部通过。happy-dom 仍会因没有本地 3000 端口的主题样式服务记录 `ECONNREFUSED`。图标生成器 `--check` 通过，221 个图标和 28 个别名。
- 上轮本机浏览器复测 65 条路径、8 种宽度共 111 个组合，检查了主题、菜单、登录注册、密码显隐、壁纸、表格选择和日期重置。快速连续请求曾触发 429，降低测试请求频率后通过。本轮在临时演示库和生产构建上使用 Playwright Chromium 追加 5 组实测。1366px 默认主题与 375px 极简主题下登录注册的 Tab、空格、回车、显隐与复选框焦点通过。文章列表封面普通悬停 scale 为 1.03，减少动效时为 none。未出现浏览器错误或警告，演示服务已关闭。
- 根目录 `python -m ruff check backend tests`、`python -m ruff format --check backend tests`、`git diff --check` 通过。后端全量初跑曾在 `tests/test_core_rate_limit_contract.py` 的 `test_both_algorithms_report_same_limit` 中 FIXED_WINDOW 与 TOKEN_BUCKET 报 `assert (0 is not None and 0 >= 1)`。单独复测该模块 12 项全过，未更改限流代码或断言。原样全量复跑 `python -m pytest -q --tb=line` 使用独立覆盖率文件，3153 项通过、23 项跳过、4 项预期失败，0 失败，覆盖率 71.95%。
- 全量复跑收集用例后才删除余下四组重复测试准备。改后 `python -m pytest -o addopts='' --no-cov -q` 指定这四个文件，26 项全过，开发库及两个安装文件的修改时间不变。另用 `pytest.main` 模拟根目录没有安装文件并禁止写入，覆盖上述四个文件以及市场、查询次数、推荐、主题色、限流、相册共十个模块，111 项全过。开发库 SHA-256 与开工前相同，SQLite 只读 quick_check 为 ok。
- 本机内存 SQLite 路由函数对照，两次预热后各测 11 次，交替跑两轮。100 个插件从 202 条 SQL 降到 3 条，中位耗时快 21.6～28.8 倍。跨 100 个相册批删从 302 条降到 4 条，快 30.4～30.7 倍。2000 组分词与相似度、75 组推荐与搜索对照结果相同。100 篇搜索样本从 40.905 ms 降到 25.106 ms。SSR 图标产物约 481 KB 降到 56 KB。

## 4. 未完成事项与下一步第一条指令

1. 若继续开发，先运行 `git status --short --branch` 和 `git diff --check`，比对本文件清单。以上测试已结束，无需再等待后台进程。
2. 若要继续量化全站提速，需要接入生产访问日志或部署级压测。当前已完成隔离数据端到端基线，但没有真实访问日志可用于推导流量比例。
3. 若另行授权修复既有行为，优先给相册单删补生产配置下的回归测试，并单独定义固定窗口最后一秒的等待时间语义。当前保持旧逻辑。

## 5. 关键约束与已排雷结论

- 先读全局、项目和两端 AGENTS.md，保留现有主题、四语、SSR、缓存及事件语义。以用户本轮补充的六条规则为准。多 Agent 只分配互不重叠的子任务。到 78～80 轮或输入接近 180K～200K 时更新交接并停下。不要写入凭据、个人敏感信息、私有代码或原始日志。
- 使用隔离测试客户端和数据库，禁止对开发库执行演示操作。旧市场路由测试启动真实应用后会同步主题，开发库已还原并核对开工前的文件哈希。
- 固定窗口末尾不足一秒时等待时间取整为 0。未修改生产限流。单删照片在生产关闭 autoflush 的配置下会多计一张，旧版同样复现，批量删除不受影响。
- 路由计时不含 HTTP 传输、渲染及真实部署负载。与基线相比，39 个开发和测试文件合计净减 6322 行，生成图标文件占 5883 行，其余净减 439 行。四组重复 fixture 定义共 320 行已全部移除。未证明全站提升 1000% 或全仓无用代码减少 50%。

## 6. 交接后继续验证（2026-12-27 UTC）

- 在 `C:\Users\Choyeon\Projects\Rosetta-baseline` 建立了基线 worktree，基线提交仍为 `d59a1862e2a69f6cb074d597697d0a1acac96fb5`。当前工作区与基线使用同一份隔离基准脚本、同一组 1000 篇文章、8 个分类、20 个标签和同一访问混合比例。
- 公开列表混合权重为列表首页 35%、分类列表 15%、热门排序 10%、搜索 12%、热榜 10%、推荐 10%、相似文章 8%。三轮重复测量取各轮中位数后，冷缓存加权平均延迟从 11.619ms 降到 8.194ms，约 1.42 倍加速。热缓存从 7.206ms 降到 5.372ms，约 1.34 倍加速。
- 冷缓存各路由的查询数中位数为 5/5/5/5/6/6/6 降到 3/3/3/2/3/3/3。搜索端点延迟约 1.76 倍加速，是这组数据中收益最大的路径。`sort=popular` 重复测量约 1.08 倍加速，未见功能回归。
- 并发 20、100 个 ASGI 请求的同一混合负载，三轮中位吞吐从冷缓存 59.84 req/s 提升到 75.37 req/s，约 1.26 倍。热缓存从 120.45 req/s 提升到 176.12 req/s，约 1.46 倍。所有请求均返回 200。
- 这些数值是单进程 ASGI 加内存 SQLite、未经过 Nginx、真实网络、PostgreSQL、浏览器渲染或生产缓存集群的相对基准。它们可以证明当前改动在相同执行条件下的相对收益，不能证明全站吞吐达到 11 倍，也不能替代生产压测。
- 交接后的静态检查通过。`ruff check backend tests`、`ruff format --check backend tests`、`git diff --check` 均通过。关键回归抽测 `tests/test_list_query_budgets.py`、`tests/test_recommendation_utils.py`、`tests/test_market_index.py`、`tests/test_retired_palette_family_is_gone.py` 共 55 项全部通过。
