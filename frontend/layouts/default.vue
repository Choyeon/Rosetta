<!--
  前台布局：AppHeader/AppFooter + 站点公告条 + SSR 主题注入守卫。
  硬契约：setup 期必须 await site.ensureLoaded / ft.ensureLoaded——首字节 HTML 才能带上
  主题 data-* 与 style.css <link>（缺了会"先默认样式闪一帧"）；useHead 只在同步阶段注册，
  await 之后严禁再触碰 head（NUXT_E1001）；onMounted + watch(route) 写 data-layout-scope=frontend
  并重新 applyThemeVisual（从 /admin 返回时视觉层被 clear 过）；公告条的可见性与关闭持久化
  在 composables/useAnnouncementBar.ts（服务端已按 is_active + 时间窗过滤，前端不重复判定）。
-->
<script setup lang="ts">
import AppHeader from '~~/components/AppHeader.vue'
import AppFooter from '~~/components/AppFooter.vue'
import { useTheme } from '~~/composables/useTheme'
import { useAuthStore } from '~~/stores/auth'
import { useI18n } from 'vue-i18n'
import { Bell, ChevronUp, X } from '~~/lib/lucide-svg-icons'
import { useFrontendTheme } from '~~/composables/useFrontendTheme'
import {
  announcementVariantClass,
  bannerIsSticky,
  canDismissAnnouncement,
  noticeToRow,
  useAnnouncementBar
} from '~~/composables/useAnnouncementBar'
import type { AnnouncementRow } from '~~/composables/useAnnouncementBar'

// 初始化 useTheme 共享状态（不调用任何会影响首渲染 DOM 的逻辑；真实偏好延后到 Hydrate 后）
useTheme()
const authStore = useAuthStore()
const ft = useFrontendTheme()
const { t } = useI18n()
const route = useRoute()

// 保证 SSR & 客户端首渲染 使用同一份从后端拉到的站点配置
const site = useSite()
await site.ensureLoaded()

/**
 * 【SSR 主题注入】前台所有走本布局的页面在 SSR 阶段就 await 主题状态，
 * 让 useFrontendTheme 内注册的 reactive useHead 在渲染 <head> 前拿到 slug/version——
 * 首字节 HTML 即带 data-rosetta-theme / data-theme / theme class / 主题 style.css <link>，
 * 浏览器渲染阻塞式加载主题 CSS，从根上消灭"先默认主题闪一帧再切极简"的问题。
 * 此前只有首页（页面自身 await）满足此条件，其余页面全靠 app:mounted 后客户端纠偏，
 * 导致归档/留言板/标签/文章页等每次进入都闪屏。
 * useHead 在 useFrontendTheme() 同步阶段注册，本 await 之后不再触碰 head，无 E1001 风险。
 */
await ft.ensureLoaded()

/**
 * 前台布局守卫：
 *   · 写 data-layout-scope=frontend（admin 会写 admin，作为主题 CSS 的双重作用域）
 *   · 重新应用 Rosetta 主题视觉层（SPA 从后台切回前台时，前台的 data-theme 被 clear 掉了，
 *     必须根据已缓存的 state.slug 重新挂回去）。
 *
 * 触发：onMounted + watch route.path。
 */
const applyFrontendShell = () => {
  if (!import.meta.client) return
  document.documentElement.setAttribute('data-layout-scope', 'frontend')
  // 如果 state.loaded 已经为真（例如在首页 /index.vue ensureLoaded 之后），直接用缓存的 slug 重挂视觉层
  // 否则留给具体页面里的 ensureLoaded 去做（避免页面未加载数据时我们用 slug=null 空跑）。
  if (ft.state.value.loaded) {
    ft.applyThemeVisual(route.path)
  }
}
onMounted(() => {
  authStore.initialize()
  applyFrontendShell()
})
// SPA 从 /admin 返回前台时需要重新挂上主题属性；同时从前台不同路径间切换时也修正布局作用域。
watch(() => route.path, () => applyFrontendShell(), { flush: 'post' })

const siteTitleForHead = computed(() => site.siteTitle.value || 'Rosetta')
useHead(() => {
  const siteTitle = siteTitleForHead.value
  const f = site.features.value
  // RSS / Sitemap 的总开关关掉后，`<link>` 指向的入口本身必须消失：
  // 留着等于告诉爬虫"这里有订阅源"，而它拿到的是 404 空壳。
  // rel 必须是字面量：unhead 按 rel 的具体值挑 link 变体，写成 string 会让整段
  // useHead 入参判给 UseHeadInput 失败（typecheck 直接红）。
  return {
    link: [
      ...(f.enable_rss
        ? [{ rel: 'alternate', type: 'application/rss+xml', title: `${siteTitle} · RSS`, href: '/rss.xml' } as const]
        : []),
      ...(f.enable_sitemap
        ? [{ rel: 'sitemap', type: 'application/xml', title: `${siteTitle} · Sitemap`, href: '/sitemap.xml' } as const]
        : [])
    ]
  }
})

// =============== 顶部公告横幅（单一来源：设置页 notice 分组）===============
// 公告管理页的多条运营公告不在这里——它们渲染在右侧栏的公告卡
// （components/AnnouncementSidebarCard.vue）。两根表面各归其位：横幅是"此刻全站要宣布的一件事"，
// 侧栏是"这一阵子的多条公告"。空配置时 noticeToRow 返回 null，整块不出现，无占位假文字。
const bannerRows = computed<AnnouncementRow[]>(() => {
  const row = noticeToRow(site.notice.value)
  return row ? [row] : []
})
const { visible: visibleAnns, dismiss: dismissAnn } = useAnnouncementBar(bannerRows)
/**
 * notice.sticky 的执行点：滚动时横幅仍然显示（设置项文案承诺的就是这个行为）。
 * 吸顶位置按顶栏自己的 header_style 分档——顶栏 sticky 时横幅必须停在它下面
 * （顶栏内层是 h-16），否则横幅被顶栏盖住，"仍然显示"变成"永远看不见"。
 */
const bannerStickyClass = computed(() => {
  if (!bannerIsSticky(site.notice.value)) return ''
  return site.navigation.value.header_style === 'sticky'
    ? 'sticky top-16 z-30'
    : 'sticky top-0 z-30'
})

/**
 * 「回到顶部」按钮：footer 分组的 show_back_to_top 此前没有任何消费点——后台把开关
 * 拨到关/开，前台都不会有任何变化。按钮本身也是新补的：滚动过 600px 才出现。
 * scrolled 首帧两端都是 false，所以 SSR 字节一致、无 hydration 风险。
 */
const showBackToTop = computed(() => site.footer.value.show_back_to_top !== false)
const scrolled = ref(false)
const onScroll = () => {
  scrolled.value = window.scrollY > 600
}
const scrollToTop = () => {
  const behavior: ScrollBehavior = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
    ? 'auto'
    : 'smooth'
  window.scrollTo({ top: 0, behavior })
}
onMounted(() => window.addEventListener('scroll', onScroll, { passive: true }))
onBeforeUnmount(() => window.removeEventListener('scroll', onScroll))
</script>

<template>
  <div class="min-h-svh bg-background font-sans antialiased flex flex-col">
    <AppHeader />

    <!-- 顶部公告横幅：只有设置页 notice 分组这一条。后端没配 / 关闭 → 整块不出现。 -->
    <div
      v-if="visibleAnns.length"
      :class="['shadow-[0_1px_0_0_var(--border)]', bannerStickyClass]"
    >
      <div
        v-for="ann in visibleAnns"
        :key="ann.id"
        data-announcement
        data-announcement-bar
        :data-announcement-type="ann.type || 'info'"
        role="region"
        :aria-label="t('a11y.announcementBar')"
        :class="['px-3 py-2 sm:px-4 sm:py-2.5 text-sm', announcementVariantClass(ann.type)]"
      >
        <div class="container mx-auto flex items-center gap-3">
          <Bell class="size-4 shrink-0 opacity-80" />
          <div class="min-w-0 flex-1 flex flex-wrap items-center gap-x-3 gap-y-1">
            <!-- 不用 truncate：公告正文允许写到 2000 字，单行截断后访客只看到十几个字，
                 等于把管理员写的内容吞掉。两行封顶 + 断词换行，既不挤压首屏也不丢信息。 -->
            <strong
              v-if="ann.title"
              class="font-medium break-words"
            >{{ ann.title }}</strong>
            <span
              v-if="ann.content && ann.content !== ann.title"
              class="line-clamp-2 break-words opacity-90"
            >{{ ann.content }}</span>
          </div>
          <button
            v-if="canDismissAnnouncement(ann)"
            type="button"
            class="shrink-0 -m-1 grid size-9 place-items-center rounded-full text-current hover:bg-black/5 dark:hover:bg-white/10 transition-colors"
            :aria-label="t('a11y.closeAnnouncement')"
            @click="dismissAnn(ann.id)"
          >
            <X class="size-4" />
          </button>
        </div>
      </div>
    </div>

    <main
      id="main"
      class="w-full min-w-0 flex-1"
    >
      <slot />
    </main>
    <AppFooter />

    <Transition name="btt">
      <button
        v-if="showBackToTop && scrolled"
        type="button"
        class="fixed z-40 grid size-11 place-items-center rounded-full border border-border bg-card/90 text-muted-foreground shadow-sm backdrop-blur transition-colors hover:text-foreground bottom-[max(1.5rem,env(safe-area-inset-bottom))] right-[max(1.5rem,env(safe-area-inset-right))]"
        :aria-label="t('a11y.backToTop')"
        @click="scrollToTop"
      >
        <ChevronUp class="size-5" />
      </button>
    </Transition>
  </div>
</template>

<style scoped>
/* 回到顶部：滚动过阈值才出现，直接 v-if 是"啪"地弹出来；给一段落位过渡。
   bottom/right 用 max(1.5rem, env(safe-area-inset-*))：iPhone 的 home indicator
   与刘海侧边距会把固定 1.5rem 的按钮压到手势条上，点不到。 */
.btt-enter-active,
.btt-leave-active { transition: opacity 220ms ease, transform 220ms cubic-bezier(0.22, 1, 0.36, 1); }
.btt-enter-from,
.btt-leave-to { opacity: 0; transform: translateY(10px) scale(0.94); }
@media (prefers-reduced-motion: reduce) {
  .btt-enter-active,
  .btt-leave-active { transition: none; }
  .btt-enter-from,
  .btt-leave-to { transform: none; }
}
</style>
