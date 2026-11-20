/**
 * 主题视觉层的客户端 DOM 操作（从 useFrontendTheme.ts 拆出，逻辑逐字保留）。
 *
 * 硬契约（改动前先读 frontend/AGENTS.md §主题解耦机制 / §主题变体契约）：
 * - SSR 字节一致：本模块所有函数都在 `import.meta.client` 守卫下运行，SSR 侧绝不触碰 DOM；
 *   SSR 首字节的主题四件套由 useFrontendTheme::registerFrontendThemeHead 的 reactive useHead 负责。
 * - 主题 <link> 只有一个构造点 themeCssHref（SSR useHead 与客户端 DOM 注入都走它），
 *   href 必须完全一致，否则会出现双 <link> / 主题升级后拿旧 CSS。
 * - 只写 `--theme-*` / `--rosetta-layout-width` 主题专属命名空间，绝不碰系统 `--primary` / `--ring`。
 * - /admin /oobe 禁止主题视觉：一律 clearThemeVisual，避免从前台 SPA 导航过来残留 data-theme。
 */
import { hexToHsl } from '~~/lib/utils'
import { bustThemeAssetCache, isThemeVisualExcluded, resolveThemeAssetPath } from '~~/lib/rosetta-themes'
import type { ThemeModsRuntime } from '~~/composables/useFrontendTheme'

/**
 * 主题 style.css 的 URL 单一构造点。
 *
 * nuxt.config routeRules 对 /themes/** 发 `max-age=31536000, immutable` 强缓存，
 * 不带版本号的 URL 意味着主题升级后访客永远拿到旧 CSS——必须携带 ?v=<theme.version>
 * 做 cache-busting。SSR（useHead）与客户端 DOM 注入两条路径都走本函数，保证
 * href 完全一致、不产生双 <link>。
 */
export function themeCssHref(slug: string, version?: string | null): string {
  return bustThemeAssetCache(resolveThemeAssetPath(slug, 'style.css'), version)
}

/**
 * 主题色 token 写入（2026-11 解耦重构）。
 *
 * 设计原则：主题 mods 的颜色**只写进主题专属命名空间**（`--theme-*`），
 * 绝不直接覆盖系统 `--primary` / `--ring`。这样：
 *   · 当主题未激活 / primary_color 为空时，系统 `--primary`（main.css :root 定义
 *     或 settings.appearance 写入）保持原样，"默认系统主题"不受任何主题干扰；
 *   · 主题若想让自己的主色影响系统组件（按钮/链接等），必须在自己的 style.css 里
 *     显式声明 `--primary: var(--theme-primary-hsl, <系统回退>)`——这是主题作者的
 *     主动选择，不是框架的强制行为；
 *   · `_clearThemeVisual` 只需移除 `--theme-*` 变量，系统 token 自动恢复，
 *     不再需要"标记属性 + 启发式判断值来源"那套脆弱机制。
 *
 * 写入的变量：
 *   · `--theme-accent-hue/sat/light`：主题强调色（HSL 分量，供主题 CSS 消费）
 *   · `--theme-primary-hsl`：主题主色（HSL 三元组字符串，如 "199 100% 33%"）
 *   · `--rosetta-layout-width`：主题版心宽度（主题专属，不影响系统）
 *
 * 【SSR 策略】
 * ensureLoaded() 里调用 apply* 发生在 `await apiFetch(...)` 之后——Nuxt SSR
 * async setup 在"第一个 await 之后"丢失同步 NuxtApp 上下文，之后调 useHead 会
 * 触发 NUXT_E1001。SSR 端的颜色 token 注入在 useFrontendTheme() 首次创建时（同步
 * 阶段）通过 `registerFrontendThemeHead()` 的 reactive useHead 完成；本函数仅在
 * 客户端 DOM 直接写（优先级最高，是最终值）。
 */
export function applyThemeColorTokens(mods: ThemeModsRuntime) {
  if (import.meta.server) return
  if (!import.meta.client) return
  const root = document.documentElement
  if (mods.accent_color) {
    const hsl = hexToHsl(mods.accent_color)
    if (hsl) {
      root.style.setProperty('--theme-accent-hue', String(Math.round(hsl.h)))
      root.style.setProperty('--theme-accent-sat', `${Math.round(hsl.s)}%`)
      root.style.setProperty('--theme-accent-light', `${Math.round(hsl.l)}%`)
    }
  }
  if (mods.layout_width) {
    root.style.setProperty('--rosetta-layout-width', `${Number(mods.layout_width)}px`)
  }
  // 主题主色只写入 --theme-primary-hsl，绝不碰 --primary / --ring。
  // 主题 style.css 可通过 `--primary: var(--theme-primary-hsl, <fallback>)` 主动接管。
  if (mods.primary_color) {
    const hsl = hexToHsl(mods.primary_color)
    if (hsl) {
      root.style.setProperty(
        '--theme-primary-hsl',
        `${Math.round(hsl.h)} ${Math.round(hsl.s)}% ${Math.round(hsl.l)}%`
      )
    }
  }
}

/**
 * 永不可应用主题视觉层的路径判定见 lib/rosetta-themes 的 THEME_VISUAL_EXCLUDE_PREFIXES
 * （/admin、/oobe）——与 middleware/layout-scope.global.ts 共用单一来源。
 *
 * 2026-09 调整：/login 与 /register 从排除名单移出。它们的 data-layout-scope
 * 是 "public-auth"（而非 "frontend"），主题 style.css 的既有规则全部带
 * [data-layout-scope="frontend"] 守卫、在认证页上不命中；因此这里允许注入
 * slug 属性 + <link>，供主题 CSS 中显式书写的 public-auth 段落（极简登录/
 * 注册页、toast 统一）消费，零耦合约束依旧成立。
 */
function _isFrontendExcludedPath(path?: string, routeFallbackPath?: string): boolean {
  // 注意：本函数**禁止在内部调用 useRoute()**——它会在 layouts/default.vue 的
  // async setup 等待 apiFetch 之后才被调度，而 "after await" 的 SSR 微任务阶段
  // 会异步丢失 NuxtApp 同步上下文 → NUXT_E1001。
  // 所有调用方（ensureLoaded / applyThemeVisual / clearThemeVisual）必须显式传 path。
  let p: string | undefined
  if (path) {
    p = path
  } else if (routeFallbackPath) {
    p = routeFallbackPath
  } else if (import.meta.client && typeof window !== 'undefined') {
    p = window.location.pathname
  }
  return isThemeVisualExcluded(p)
}

/**
 * 所有曾注入过的主题 style.css <link> 注册表（slug → HTMLLinkElement）。
 * 共享给 _clearThemeVisual（admin 清理）与 applyThemeVisual（前台加载/切换）两边共同使用。
 * 【声明位置必须在 _clearThemeVisual 之前，避免 TDZ 错误】
 */
const _INSTALLED_LINKS = new Map<string, HTMLLinkElement>()

/** 手动兜底 <link> 的标记属性（区别于 unhead 注入的正主节点）。 */
const MANUAL_ATTR = 'data-rosetta-manual'

/**
 * 【单一手动兜底节点】跨 slug 复用同一个 <link> 元素、只切换 href——
 * 手动路径全生命周期最多存在一个节点，天然杜绝"多次 install 叠出多个兜底 link"。
 */
let _manualLink: HTMLLinkElement | null = null
/** 当前手动兜底节点服务的 slug（用于精确回收 _INSTALLED_LINKS 中的登记项）。 */
let _manualLinkSlug: string | null = null
/**
 * 【事件驱动移交】unhead 响应式节点到位前，用 MutationObserver 监听 <head>；
 * 正主一出现立即摘除兜底并认领——取代历史 setTimeout(400) 定时竞态
 * （400ms 不是"就绪信号"只是经验值：unhead 晚于 400ms flush 时兜底与正主
 * 双 <link> 长期共存重复加载，且旧定时器在 slug 切换/清理后仍会迟到触发）。
 */
let _handoffObserver: MutationObserver | null = null

function _stopHandoff() {
  if (_handoffObserver) {
    _handoffObserver.disconnect()
    _handoffObserver = null
  }
}

function _removeManualLink() {
  _stopHandoff()
  if (_manualLink) {
    if (_manualLinkSlug) _INSTALLED_LINKS.delete(_manualLinkSlug)
    _manualLink.remove()
    _manualLink = null
    _manualLinkSlug = null
  }
}

/**
 * 若 unhead 正主节点（id=rosetta-theme-css-<slug>）已在 <head> 中：
 * 摘除同 slug 的手动兜底、认领正主。返回是否完成认领（供移交观察器判定）。
 *
 * 认领前置条件：节点 href 与当前构造的 wantHref 完全一致——
 * 主题 CSS 走 immutable 强缓存，unhead 在 flush 窗口内可能仍持有上一
 * slug/version 的旧节点；认领 stale 节点再摘兜底会导致主题 CSS 掉帧
 * （白屏一瞬）。unhead 的响应式 flush 完成后本观察器会再次命中新版本节点。
 */
function _adoptCanonicalLink(slug: string, wantHref: string): boolean {
  const headLink = document.querySelector<HTMLLinkElement>(
    `link[rel="stylesheet"][id="rosetta-theme-css-${slug}"]`
  )
  if (!headLink) return false
  // 版本核对：unhead 在 flush 窗口内可能仍持有上一 slug/version 的旧节点，
  // 只有 href 与当前构造完全一致才算"服务本版本的正主"。
  const href = headLink.getAttribute('href') || ''
  if (href !== wantHref) return false
  if (_manualLink && _manualLinkSlug === slug) {
    _INSTALLED_LINKS.delete(slug)
    _removeManualLink()
  }
  _INSTALLED_LINKS.set(slug, headLink)
  _stopHandoff()
  return true
}

function _startHandoff(slug: string, wantHref: string) {
  _stopHandoff()
  if (typeof MutationObserver === 'undefined' || typeof document === 'undefined') return
  _handoffObserver = new MutationObserver(() => {
    // 观察回调里重新核对 href：unhead 可能先挂旧版本节点、随后原地更新，
    // 只有命中当前 wantHref 的节点才是可以接班的正主。
    if (_adoptCanonicalLink(slug, wantHref)) _stopHandoff()
  })
  _handoffObserver.observe(document.head, {
    childList: true,
    subtree: true,
    // unhead 对已收养的同 id 节点可能原地更新 href（主题升级 ?v=）而非重新插入，
    // 只监听 childList 会错过这种移交时机。
    attributes: true,
    attributeFilter: ['href']
  })
}

/**
 * 匹配主题 slug class 的正则：`theme-` 后接小写字母/数字/连字符。
 * 故意不匹配 `theme-grow` / `theme-shrink`（明暗切换过渡 class，归 useTheme 管）。
 * 不再依赖 KNOWN_ROSETTA_THEMES 硬编码白名单——市场安装的新主题 slug 同样能被清理。
 */
const THEME_SLUG_CLASS_RE = /^theme-[a-z0-9]+(?:-[a-z0-9]+)*$/

/**
 * 移除 Rosetta 主题写入的 `theme-{slug}` class。
 * 用 slug 模式匹配而非白名单，保证未知主题（市场安装）也能被精确清理，
 * 同时绝不误伤 `theme-grow` / `theme-shrink`（useTheme 的明暗切换过渡 class）。
 */
function _removeRosettaThemeClasses(root: HTMLElement) {
  const toRemove: string[] = []
  for (const cls of root.classList) {
    if (THEME_SLUG_CLASS_RE.test(cls) && cls !== 'theme-grow' && cls !== 'theme-shrink') {
      toRemove.push(cls)
    }
  }
  for (const cls of toRemove) root.classList.remove(cls)
}

/**
 * 彻底清理 <html> 上的 Rosetta 主题视觉痕迹：
 *   · theme-{slug} class（slug 模式匹配，保留 theme-grow/theme-shrink）
 *   · data-rosetta-theme 属性
 *   · data-theme 属性（仅当值非系统明暗值 light/dark 时移除，避免破坏 useTheme）
 *   · 已注入的 /themes/<slug>/style.css <link>
 *   · 主题专属命名空间变量（--theme-* / --rosetta-layout-width）
 *
 * 【不触碰系统 token】：绝不移除 --primary / --ring——它们由 main.css :root 定义
 * 或 settings.appearance 管理，主题系统不再直接写它们（2026-11 解耦）。
 * 清理 --theme-* 后，系统 --primary 自动恢复为 CSS 定义值或 settings 值。
 *
 * 此函数 idempotent，admin 布局 onMounted / 路由切换时主动调用，保证后台永远是
 * shadcn 原生样式，不被前端主题 CSS 误伤。
 */
function _clearThemeVisual() {
  if (!import.meta.client) return
  const root = document.documentElement

  // 1) 清理 class（slug 模式匹配，不按 theme- 前缀盲删）
  _removeRosettaThemeClasses(root)

  // 2) 清理 data-* 属性
  root.removeAttribute('data-rosetta-theme')
  const currentDT = root.getAttribute('data-theme')
  // 仅移除非系统明暗值（light/dark 由 useTheme 管理，不归主题系统管）
  if (currentDT && currentDT !== 'light' && currentDT !== 'dark') {
    root.removeAttribute('data-theme')
  }

  // 3) 清理 <link>（含已被 unhead/中间件摘走、Map 里剩的失联节点）
  _removeManualLink()
  for (const [k, el] of _INSTALLED_LINKS) {
    el.remove()
    _INSTALLED_LINKS.delete(k)
  }

  // 4) 清理主题专属命名空间变量（绝不碰 --primary / --ring）
  root.style.removeProperty('--theme-accent-hue')
  root.style.removeProperty('--theme-accent-sat')
  root.style.removeProperty('--theme-accent-light')
  root.style.removeProperty('--theme-primary-hsl')
  root.style.removeProperty('--rosetta-layout-width')
}

export function applyThemeVisual(slug: string | null, version?: string | null, explicitPath?: string) {
  // ===== SSR 策略：同步阶段 reactive useHead 已全权负责 =====
  // 见 useFrontendTheme() 导出函数顶部的 useHead(() => {…state.value…}) 注册。
  // ensureLoaded -> applyThemeVisual 的调用链发生在 await apiFetch 之后，
  // 此时 SSR 已丢失同步 NuxtApp 上下文，任何 useHead 调用都会触发 NUXT_E1001
  // 并连带子组件 undefined vnode 渲染失败。SSR 端直接 return。
  if (import.meta.server) return
  if (!import.meta.client) return
  // 【关键安全出口】admin / oobe 等禁止主题路径：
  // 不应用任何主题，反而彻底清理已写入的属性/链接/class，
  // 避免从前台 SPA 导航过来时 data-theme 等残留导致后台 UI 错乱。
  if (_isFrontendExcludedPath(explicitPath)) {
    _clearThemeVisual()
    return
  }

  const root = document.documentElement

  // 1) 先清理"旧 slug 不等于新 slug"的那部分（保留旧 link → 新 slug 相同命中缓存分支）
  _removeRosettaThemeClasses(root)
  root.removeAttribute('data-rosetta-theme')
  const currentDataTheme = root.getAttribute('data-theme')
  // 仅清理非系统明暗值（light/dark 由 useTheme 管理），不再依赖 KNOWN_ROSETTA_THEMES
  if (currentDataTheme && currentDataTheme !== 'light' && currentDataTheme !== 'dark') {
    root.removeAttribute('data-theme')
  }
  for (const [k, el] of _INSTALLED_LINKS) {
    if (k !== slug) {
      // 手动兜底节点走专用回收（同步置空 _manualLink / 断开移交观察器），
      // 否则会留下"已从 DOM 摘除但变量仍指向"的失联节点，破坏单一节点复用不变量。
      if (el === _manualLink) _removeManualLink()
      else {
        el.remove()
        _INSTALLED_LINKS.delete(k)
      }
    }
  }
  // 孤儿 <link> 兜底清理：SSR 强缓存页面的旧主题 link 由 Unhead 从 payload 收养，
  // 客户端纠偏换 slug 后 Unhead 的 reactive diff 不保证摘除它（实测会双 link 共存）。
  // 凡 id 命中标准前缀但不属于当前 slug 的主题样式表，一律视为陈旧节点移除。
  const keepId = slug ? `rosetta-theme-css-${slug}` : ''
  document
    .querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"][id^="rosetta-theme-css-"]')
    .forEach((el) => {
      if (el.id !== keepId) el.remove()
    })

  // 2) 去激活（没有 slug）→ 到此结束（上方已做清理）
  if (!slug) return

  // 3) 应用新 slug
  root.classList.add(`theme-${slug}`)
  root.setAttribute('data-rosetta-theme', slug)
  // 兼容 style.css 里广泛使用的 [data-theme="<slug>"] 前缀选择器。
  // 不覆盖明暗模式占用的 light/dark 值（useTheme 管理）。
  const existingDT = root.getAttribute('data-theme')
  if (!existingDT || (existingDT !== 'light' && existingDT !== 'dark')) {
    root.setAttribute('data-theme', slug)
  }

  // Map 里的节点必须"仍在 DOM 上且 href 命中当前版本"才算已安装；
  // 否则视为失联（被 unhead flush / 中间件摘走，或主题升级换了 ?v=），重新安装。
  const wantHref = themeCssHref(slug, version)
  const known = _INSTALLED_LINKS.get(slug)
  if (known?.isConnected && known.getAttribute('href') === wantHref) return
  if (known) {
    if (known === _manualLink) _removeManualLink()
    else known.remove()
    _INSTALLED_LINKS.delete(slug)
  }
  // 主题 <link> 有两个潜在来源：
  //   · useHead 响应式注入（SSR 首字节 / 客户端 slug 变化后由 unhead 批量 flush，
  //     其时机不确定，不能用一次同步检查判定）
  //   · 本函数的 DOM 直接注入（ssr:false 认证页 / error 页等纯客户端路径的兜底）
  // 策略（事件驱动，无定时竞态）：
  //   1. 先认领 head 中已存在的正主（id 命中且 href 等于当前版本）；
  //   2. 否则复用单一手动兜底节点（只切 href，不再新建第二个）；
  //   3. 用 MutationObserver 监听 <head>，正主 flush 到位的那一帧立即
  //      摘除兜底、认领正主——替代历史 setTimeout(400) 经验值移交
  //      （unhead 晚于 400ms flush 时双 link 长期共存重复加载；切换/清理后
  //      迟到的定时器还会操作已失效的节点）。
  // 移交观察器由 _clearThemeVisual / slug 切换 / 认领成功三处共同回收，无泄漏。
  if (!_adoptCanonicalLink(slug, wantHref)) {
    if (!_manualLink) {
      _manualLink = document.createElement('link')
      _manualLink.rel = 'stylesheet'
      _manualLink.setAttribute(MANUAL_ATTR, '1')
      _manualLink.onerror = () => {
        // 仅当失败的仍是当前服务中的兜底节点时回收（href 切换在途的旧 onerror 忽略）
        if (_manualLink && _manualLinkSlug && _INSTALLED_LINKS.get(_manualLinkSlug) === _manualLink) {
          _INSTALLED_LINKS.delete(_manualLinkSlug)
          _removeManualLink()
        }
      }
      document.head.appendChild(_manualLink)
    }
    _manualLinkSlug = slug
    _INSTALLED_LINKS.set(slug, _manualLink)
    _manualLink.setAttribute('href', wantHref)
    _startHandoff(slug, wantHref)
  }
}

/**
 * 对外暴露的清理入口：由 admin.vue / login.vue 等非前台布局调用，
 * 保证进入这些路由时 html 永远不保留 Rosetta 主题的视觉钩子。
 */
export function clearThemeVisual() {
  _clearThemeVisual()
}
