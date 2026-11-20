/**
 * useFrontendTheme
 * -----------------
 * 读取当前公开启用的 Rosetta 主题（GET /api/themes/active），把它的 mods / slug / schema
 * 以 SSR-safe 的 useState 形式暴露给全站。
 *
 * 主题 mods 与 settings 的职责划分（2026-11 解耦）：
 *   - 主色 primary_color：theme 写入 --theme-primary-hsl（主题专属命名空间），
 *     绝不碰系统 --primary。主题 CSS 可 `--primary: var(--theme-primary-hsl, <回退>)
 *     !important` 主动接管系统主色；未激活主题时系统 --primary 由 settings/CSS 定义。
 *   - 强调色 accent_color：theme 写入 --theme-accent-hue/sat/light（主题专属）。
 *   - 内容区宽度 layout_width：theme 写入 --rosetta-layout-width（主题专属）。
 *   - Hero 大标题 / 副标题：theme 若定义则覆盖 settings.hero（文案部分）
 *   - 页脚版权文字：theme 若定义则覆盖 settings.footer
 *   - 侧边栏开关 / 位置、首页每行文章数、作者卡、相关文章：theme 独立来源
 *   - 若没有任何主题 active → 全部 fallback 到 settings 默认值
 *
 * 数据安全：
 *   - 所有派生值均放在 computed 内；即使公共接口偶发失败，也永远返回定义了类型的默认值，
 *     不会让调用方遇到 undefined 导致 hydration mismatch。
 */
import { apiFetch } from '~~/composables/useApi'
import { hexToHsl } from '~~/lib/utils'
import { clampThemeWidth, isThemeVisualExcluded, KNOWN_ROSETTA_THEMES, resolveThemeAssetPath } from '~~/lib/rosetta-themes'
import { applyThemeColorTokens, applyThemeVisual, clearThemeVisual, themeCssHref } from '~~/lib/themeVisualDom'

type JsonObject = Record<string, unknown>

export interface FrontendThemeInfo {
  slug: string | null
  name: string | null
  version: string | null
  screenshot_urls: string[]
  mods: ThemeModsRuntime
  mods_schema: JsonObject | null
  loaded: boolean
  /** 主题 manifest 的 tags 数组（如 ["minimal"]），供前端派生渲染变体。
   *  不再用硬编码 slug 集合判定主题族系——新主题只需在 manifest 里声明 tag 即可被识别。 */
  tags: string[]
  /** 处于「预览模式」：slug 来自 ?rosetta_theme_preview= 查询参数而非后端 active 主题。 */
  previewing: boolean
}

/** 与 editorial-wp-style rosetta-theme.json 一致；未来新主题新增键这里可以不立刻改动。 */
export interface ThemeModsRuntime {
  hero_title: string
  hero_subtitle: string
  layout_width: number
  show_sidebar: boolean
  sidebar_position: 'left' | 'right'
  /** 1~6 的整数。旧版本硬编码 2|3|4，会把极简主题的 1 列配置误杀回默认 3。 */
  posts_per_row: number
  accent_color: string
  primary_color: string
  show_author_box: boolean
  show_related_posts: boolean
  show_avatar: boolean
  footer_text: string
  [k: string]: unknown
}

const MODS_DEFAULTS: ThemeModsRuntime = {
  hero_title: '',
  hero_subtitle: '',
  layout_width: 1200,
  show_sidebar: true,
  sidebar_position: 'right',
  posts_per_row: 3,
  accent_color: '',
  primary_color: '',
  show_author_box: true,
  show_related_posts: true,
  show_avatar: true,
  footer_text: ''
}

/**
 * 【默认主题 = 平级主题包 · 2026-09 架构解耦】
 * editorial-wp-style 的视觉皮肤完整存放在自己的 style.css（main.css 已退化为
 * 主题中性基础设施）。当后端"无激活主题"或 /themes/active 请求失败时，
 * 前台回退加载这份默认主题，保证渲染路径上永远恰好有一个完整主题 CSS。
 * version 必须与 themes/editorial-wp-style/rosetta-theme.json 保持同步
 * （用作 style.css ?v= 缓存击穿键）。
 */
export const DEFAULT_THEME_SLUG = 'editorial-wp-style'
export const DEFAULT_THEME_NAME = '默认主题'
export const DEFAULT_THEME_VERSION = '1.3.0'

const useThemeState = () =>
  useState<FrontendThemeInfo>('frontend-theme:state', () => ({
    // 初始即指向默认主题：SSR 兜底（后端故障 / 无激活主题）下首字节
    // 仍能渲染出完整主题皮肤，而非中性骨架。ensureLoaded 成功后被真实值覆盖。
    slug: DEFAULT_THEME_SLUG,
    name: DEFAULT_THEME_NAME,
    version: DEFAULT_THEME_VERSION,
    screenshot_urls: [],
    mods: { ...MODS_DEFAULTS },
    mods_schema: null,
    loaded: false,
    tags: [],
    previewing: false
  }))

function mergeMods(mods: unknown): ThemeModsRuntime {
  const out: ThemeModsRuntime = { ...MODS_DEFAULTS }
  if (!mods || typeof mods !== 'object' || Array.isArray(mods)) return out
  const raw = mods as JsonObject
  for (const k of Object.keys(MODS_DEFAULTS) as (keyof ThemeModsRuntime)[]) {
    const v = raw[k]
    switch (k) {
      case 'layout_width': {
        // 区间与默认值单源在 lib/rosetta-themes::clampThemeWidth（640–1200，兜底 880）。
        // 键缺失 / 空值时保留 MODS_DEFAULTS（editorial 语义的 1200），不被动钳到 880；
        // 越界值由 clamp 贴边收敛，不再整条退回默认。
        if (v !== null && v !== undefined && v !== '' && Number.isFinite(Number(v)))
          out.layout_width = clampThemeWidth(v)
        break
      }
      case 'posts_per_row': {
        const n = Number(v)
        if (Number.isInteger(n) && n >= 1 && n <= 6) out.posts_per_row = n
        break
      }
      case 'show_sidebar':
      case 'show_author_box':
      case 'show_related_posts':
      case 'show_avatar':
        if (typeof v === 'boolean') out[k] = v
        break
      case 'sidebar_position':
        if (v === 'left' || v === 'right') out.sidebar_position = v
        break
      case 'hero_title':
      case 'hero_subtitle':
      case 'accent_color':
      case 'primary_color':
      case 'footer_text':
        if (typeof v === 'string') out[k] = v
        break
    }
  }
  // 主题特有 mods（MODS_DEFAULTS 未声明的键，如 astro 的 1 列配置之外的扩展项）
  // 原样透传——组件可经 mods 的 [k: string]: unknown 索引访问，不再被静默丢弃。
  for (const k of Object.keys(raw)) {
    if (!(k in MODS_DEFAULTS)) out[k] = raw[k]
  }
  return out
}

/**
 * 归一 manifest.screenshot_urls 为可渲染 URL 列表。
 * 相对/根/绝对三种书写的解析规则统一在 lib 的 resolveThemeAssetPath。
 */
function normalizeScreenshotUrls(slug: string | null, raws: unknown): string[] {
  if (!Array.isArray(raws)) return []
  const out: string[] = []
  for (const r of raws) {
    if (typeof r !== 'string' || !r) continue
    const resolved = resolveThemeAssetPath(slug, r)
    if (resolved) out.push(resolved)
  }
  return out
}

/**
 * ensureLoaded 的 in-flight 去重表：**以 NuxtApp 实例为键**，全 app 共享一个请求。
 *
 * 键必须是 NuxtApp 而不是 useState 返回的 ref：Nuxt 的 useState 实现是
 * `toRef(nuxtApp.payload.state, key)`，每次调用都新建一个 ObjectRefImpl 包装，
 * 所以每个 useFrontendTheme() 调用方拿到的是**不同的对象**。以 ref 为键时去重表
 * 只在同一个 composable 实例内命中——全站 10+ 个调用方等于 10+ 个独立键，首屏
 * 每个调用方各发一条。实测首页（plugin + layouts/default + pages/index 三处
 * 在 app:mounted 各排一次纠偏）稳定发出 3 条 GET /api/themes/active。
 * 用 WeakMap 而非模块级单值，避免 SSR 跨请求串用彼此的 state。
 */
const _ensureInflight = new WeakMap<object, Promise<FrontendThemeInfo>>()

/**
 * 记录"本客户端会话内真正发过请求并验证过"的 NuxtApp（同样不能用 ref 做键，见上）。
 * SSR payload hydrate 出来的 loaded=true 不算——公开页 HTML 可能来自 Nitro
 * SWR 缓存（'/' 300s，/archive 等最长 3600s），缓存窗口内后台可能已切换主题，
 * 若客户端无条件信任 hydrated 闩锁，页面会一直停留在旧主题直到缓存过期。
 * 因此客户端首次 ensureLoaded 必须补拉一次 /themes/active 做纠偏；同一会话内
 * 后续调用（SPA 路由切换）命中本集合，不再重复请求。
 */
const _clientFetched = new WeakSet<object>()

/** 已完成首帧挂载的客户端 app（仅纠偏调度用；SSR 恒不登记）。 */
const _appMounted = new WeakSet<object>()

/**
 * 【app 级唯一注册点】主题四件套（htmlAttrs / <link> / 颜色 token <style>）的响应式 head 入口。
 *
 * 为什么必须放在 app 级插件（plugins/01-site-bootstrap.global.ts）里、而不是
 * useFrontendTheme() 内部：
 *   · useHead() 在组件 setup 中调用会被绑定到该组件的 effect scope，组件卸载时
 *     unhead **dispose 整条 head entry**。全站有 10+ 处调用 useFrontendTheme()
 *     （layouts / pages / AppFooter / error.vue / useSite），每次 SPA 导航都会
 *     卸载旧页、挂载新页 → 多条持有同一 `rosetta-theme-css-<slug>` <link> 的
 *     entry 被反复 dispose / 重建，中间存在"head 里没有任何主题 <link>"的窗口
 *     → 浏览器以 main.css 的中性基座重绘一帧 → 观感就是「默认主题闪一下，
 *     然后极简主题又回来了」。
 *   · 02-hydration-safety 的 soft CSR remount（rootKey++）会整棵重挂组件树，
 *     同样触发上述 dispose 风暴；app 级 entry 不属于任何组件 scope，remount
 *     期间恒定存在，主题 <link> 永不掉落。
 *
 * 必须在 NuxtApp 上下文（插件 / setup）内调用，且整个 app 生命周期只调用一次。
 */
export function registerFrontendThemeHead() {
  const state = useThemeState()
  const route = useRoute()

  // =========================================================================
  // 【SSR 核心：同步阶段注册 reactive useHead】
  // 永远不要把 useHead() 放在 ensureLoaded() 的 await apiFetch(...) 之后调用——
  // Nuxt SSR async setup 在"第一个 await 之后"会丢失同步 NuxtApp 上下文，
  // 在此之后调 useHead 会触发 NUXT_E1001，子组件 VNode 会被渲染为 undefined。
  //
  // 注册之后，ensureLoaded 改写 state.value 的 slug / mods 变化都会被 Unhead
  // 自动追踪并响应式刷新 head / htmlAttrs，首字节 HTML 即包含主题四件套 +
  // 颜色 tokens，全程零 E1001。
  // =========================================================================
  useHead(() => {
    const s = state.value
    const excluded = isThemeVisualExcluded(route.path)

    // 1) htmlAttrs：data-rosetta-theme / data-theme / theme-{slug} class
    const htmlAttrs: Record<string, string> = {}
    // 3) style tokens 先构建（与 slug 无关的部分初始化）
    const styleTokens: string[] = []
    // 2) theme CSS <link>（条件命中后用字面量构造，let TS 推断精确 literal 类型）
    type LinkItem = { rel: 'stylesheet', href: string, id: string }
    let link: LinkItem[] = []

    if (s.slug && !excluded) {
      htmlAttrs['data-rosetta-theme'] = s.slug
      htmlAttrs['data-theme'] = s.slug
      htmlAttrs['class'] = `theme-${s.slug}`
      link = [
        {
          rel: 'stylesheet',
          href: themeCssHref(s.slug, s.version),
          id: `rosetta-theme-css-${s.slug}`
        }
      ]

      // accent → --theme-accent-hue/sat/light
      if (s.mods.accent_color) {
        const hsl = hexToHsl(s.mods.accent_color)
        if (hsl) {
          styleTokens.push(`--theme-accent-hue:${Math.round(hsl.h)}`)
          styleTokens.push(`--theme-accent-sat:${Math.round(hsl.s)}%`)
          styleTokens.push(`--theme-accent-light:${Math.round(hsl.l)}%`)
        }
      }
      // primary → --theme-primary-hsl（主题专属命名空间，不碰系统 --primary/--ring）
      if (s.mods.primary_color) {
        const hsl = hexToHsl(s.mods.primary_color)
        if (hsl) {
          styleTokens.push(
            `--theme-primary-hsl:${Math.round(hsl.h)} ${Math.round(hsl.s)}% ${Math.round(hsl.l)}%`
          )
        }
      }
      // layout width → --rosetta-layout-width（主题 CSS 消费窄栏宽度）
      if (s.mods.layout_width) {
        styleTokens.push(`--rosetta-layout-width:${Number(s.mods.layout_width)}px`)
      }
    }

    type StyleItem = { id: 'rosetta-theme-color-tokens', innerHTML: string }
    const style: StyleItem[] = styleTokens.length
      ? [{ id: 'rosetta-theme-color-tokens', innerHTML: `:root{${styleTokens.join(';')}}` }]
      : []

    return { htmlAttrs, link, style }
  })
}

export function useFrontendTheme() {
  const state = useThemeState()
  const route = useRoute()
  // 在 composable 创建（同步、上下文有效）时捕获 nuxtApp：纠偏调度要在 app:mounted 上挂 hook。
  const nuxtApp = useNuxtApp()

  const mods = computed<ThemeModsRuntime>(() => state.value.mods)
  const isActive = computed(() => !!state.value.slug)
  const slug = computed(() => state.value.slug)
  const name = computed(() => state.value.name)
  /** 主题 manifest 声明的 tags（如 ["minimal"]），单一来源：后端 /themes/active 返回值。 */
  const tags = computed<string[]>(() => state.value.tags)
  /** 当前主题是否为极简族系——由 manifest tags 含 "minimal" 派生，不再硬编码 slug 集合。
   *  新极简主题只需在 rosetta-theme.json 的 tags 里加 "minimal"，全站组件自动切换极简变体。 */
  const isMinimal = computed(() => state.value.tags.includes('minimal'))

  /** 主题显式设置了值，覆盖 / 合并上层 settings 的辅助开关（组件里直接用）。 */
  const override = {
    primary_color: computed(() => mods.value.primary_color || undefined),
    accent_color: computed(() => mods.value.accent_color || undefined),
    layout_width: computed(() => (isActive.value ? mods.value.layout_width : undefined)),
    hero_title: computed(() => mods.value.hero_title || undefined),
    hero_subtitle: computed(() => mods.value.hero_subtitle || undefined),
    footer_text: computed(() => mods.value.footer_text || undefined)
  }

  const showSidebar = computed(() => mods.value.show_sidebar)
  const sidebarPosition = computed(() => mods.value.sidebar_position)
  const postsPerRow = computed(() => mods.value.posts_per_row)
  const showAuthorBox = computed(() => mods.value.show_author_box)
  const showRelatedPosts = computed(() => mods.value.show_related_posts)
  const showAvatar = computed(() => mods.value.show_avatar !== false)
  const previewing = computed(() => state.value.previewing)

  /** 真实请求体：拉 /themes/active、写 state、应用颜色 token 与视觉层；并发调用共享 in-flight。 */
  function _startFetch(): Promise<FrontendThemeInfo> {
    const running = _ensureInflight.get(nuxtApp)
    if (running) return running
    const task = (async (): Promise<FrontendThemeInfo> => {
      let data: JsonObject | null = null
      let requestFailed = false
      // ── 预览模式：?rosetta_theme_preview=<slug> ──────────────────────────
      // 由后台「主题管理」的预览按钮打开新标签页触发。仅允许 KNOWN_ROSETTA_THEMES
      // 白名单内的 slug，覆盖 state.slug 以挂载该主题的 style.css + htmlAttrs，
      // 但不改动后端 active 主题。mods 沿用 active 主题（或默认值）——内建主题的
      // 视觉差异主要在 style.css，slug 覆盖即可得到忠实预览。
      // 必须在任何 await / 早退之前解析：请求失败分支也要能应用预览。
      const previewRaw = route.query.rosetta_theme_preview
      const previewSlug = Array.isArray(previewRaw) ? previewRaw[0] : previewRaw
      const wantPreview = typeof previewSlug === 'string' && KNOWN_ROSETTA_THEMES.has(previewSlug)
        ? previewSlug
        : null
      type ThemeActiveResp = { success: boolean, data: JsonObject | null }
      try {
        const resp = await apiFetch<ThemeActiveResp>('/themes/active', {
          method: 'GET',
          // 预览模式必须向服务端要**被预览主题自己**的 version / mods：
          // 否则 ?v= 缓存击穿键与 layout_width 等 mods 全部来自激活主题，
          // 预览出来的极简主题会套用默认主题的 1200px 版心、并挂在错误的
          // style.css 缓存键上。
          query: wantPreview ? { preview: wantPreview } : undefined,
          silentToast: true
        })
        data
          = resp && typeof resp === 'object' && (resp as ThemeActiveResp).success
            ? ((resp as ThemeActiveResp).data as JsonObject | null) ?? null
            : null
      } catch {
        // 网络/后端故障：与「成功但无激活主题」(data=null) 严格区分——
        // 前者不写 loaded 闩锁，下一次路由/组件仍会重试；后者正常落 latch。
        requestFailed = true
      }

      if (requestFailed) {
        // 保留现有 state（可能来自 SSR/上次成功），不覆盖、不闩锁。
        // 但预览参数必须仍然生效：后端冷启动/重启的瞬时不可达不该让后台
        // 「预览」按钮打开的新标签页静默退回当前激活主题。
        if (wantPreview && state.value.slug !== wantPreview) {
          state.value.slug = wantPreview
          state.value.previewing = true
          applyThemeColorTokens(state.value.mods)
          applyThemeVisual(state.value.slug, state.value.version)
        }
        return state.value
      }

      if (data && typeof data === 'object') {
        state.value.slug = typeof data.slug === 'string' ? data.slug : null
        state.value.name = typeof data.name === 'string' ? data.name : null
        state.value.version = typeof data.version === 'string' ? data.version : null
        state.value.screenshot_urls = normalizeScreenshotUrls(
          state.value.slug,
          Array.isArray(data.screenshot_urls) ? data.screenshot_urls : []
        )
        state.value.mods = mergeMods(data.mods)
        state.value.mods_schema
          = data.mods_schema && typeof data.mods_schema === 'object' && !Array.isArray(data.mods_schema)
            ? (data.mods_schema as JsonObject)
            : null
        state.value.tags = Array.isArray(data.tags)
          ? data.tags.filter((t: unknown) => typeof t === 'string')
          : []
      } else {
        // 【默认主题平级兜底 · 2026-09 解耦架构】
        // "无激活主题"不再让前台裸奔（slug=null）：直接回退加载内置默认主题
        // editorial-wp-style 的完整 CSS。前台任何时刻都恰好有一个完整主题在
        // 渲染路径上，不存在"先出中性骨架再补皮肤"的中间帧。
        // Admin 的「使用中」徽标读的是主题列表 API 的 is_active，不受此兜底影响。
        state.value.slug = DEFAULT_THEME_SLUG
        state.value.name = DEFAULT_THEME_NAME
        state.value.version = DEFAULT_THEME_VERSION
        state.value.screenshot_urls = []
        state.value.mods = { ...MODS_DEFAULTS }
        state.value.mods_schema = null
        state.value.tags = []
      }

      // 预览模式覆盖（解析在请求之前完成，见函数开头 wantPreview）
      if (wantPreview) {
        state.value.slug = wantPreview
        state.value.previewing = true
      } else {
        state.value.previewing = false
      }

      state.value.loaded = true
      // 本 app 已完成一次真实验证请求：同一客户端会话内后续 ensureLoaded 直接命中闩锁。
      _clientFetched.add(nuxtApp)
      applyThemeColorTokens(state.value.mods)
      applyThemeVisual(state.value.slug, state.value.version)
      return state.value
    })().finally(() => {
      if (_ensureInflight.get(nuxtApp) === task) _ensureInflight.delete(nuxtApp)
    })
    _ensureInflight.set(nuxtApp, task)
    return task
  }

  async function ensureLoaded(opts?: { force?: boolean }): Promise<FrontendThemeInfo> {
    if (state.value.loaded && !opts?.force) {
      if (import.meta.client && !_clientFetched.has(nuxtApp)) {
        // Hydrate 自 SWR 缓存页面的 loaded=true 不可信（缓存窗口内后台可能已换主题）。
        // 纠偏请求必须推迟到首帧挂载完成后（app:mounted）再发：本函数会被
        // 01-site-bootstrap 插件在 mount 之前 await，若 setup 期直接发请求，响应可能
        // 先于 Layout/Page 首帧渲染落地，把 isMinimalTheme 等模板分支翻到"新主题"，
        // 与服务端缓存的"旧主题"HTML 产生 Hydration mismatch。挂载完成后纠偏只是
        // 一次普通响应式更新，reactive state + useHead/applyThemeVisual 自动应用到 DOM。
        const fire = () => {
          _startFetch().catch(() => { /* 请求体内部已兜底 */ })
        }
        if (_appMounted.has(nuxtApp)) {
          fire()
        } else {
          nuxtApp.hook('app:mounted', () => {
            _appMounted.add(nuxtApp)
            fire()
          })
        }
      }
      return state.value
    }
    return _startFetch()
  }

  /**
   * 强制刷新内存 mods：重新拉取 /themes/active 并应用颜色 token 与视觉层。
   * 由后台 Customizer 保存 mods 后调用，保证全站立刻反映主题自定义。
   */
  async function reload() {
    try {
      await ensureLoaded({ force: true })
    } catch {
      /* ensureLoaded 内部兜底；这里永远不向外抛异常 */
    }
  }

  return {
    state,
    mods,
    isActive,
    slug,
    name,
    tags,
    isMinimal,
    override,
    showSidebar,
    sidebarPosition,
    postsPerRow,
    showAuthorBox,
    showRelatedPosts,
    showAvatar,
    previewing,
    ensureLoaded,
    reload,
    clearThemeVisual,
    applyThemeColorTokens: () => applyThemeColorTokens(state.value.mods),
    applyThemeVisual: (path?: string) =>
      applyThemeVisual(state.value.slug, state.value.version, path)
  }
}
