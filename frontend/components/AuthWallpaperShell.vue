<!-- 登录与注册共用的非极简主题外壳。页面保留表单、壁纸开关与登录态初始化顺序。 -->
<script setup lang="ts">
import { ArrowLeft, ChevronLeft, ChevronRight, RefreshCw } from '@lucide/vue'
import type { useBingWallpaper } from '~~/composables/useBingWallpaper'

const props = defineProps<{
  heading: string
  title: string
  description: string
  errorMessage: string
  bingWallpaperEnabled: boolean
  wallpaper: ReturnType<typeof useBingWallpaper>
}>()

const { t } = useI18n()
const {
  images,
  loading: wallpaperLoading,
  currentIdx,
  currentImage,
  fetchWallpapers,
  selectDay,
  getBingOfficialLink
} = props.wallpaper
const thumbError = ref(false)
const totalDays = computed(() => Math.max(1, images.value.length))
const canGoBackward = computed(() => currentIdx.value + 1 < totalDays.value)

// 最终用于背景的大图 URL
const wallpaperUrl = computed(() => {
  const img = currentImage.value
  if (!img) return ''
  return img.uhdUrl || img.fullUrl || ''
})

// 版权胶囊优先使用 Bing 缩略图，加载失败时回退站点图标。
const currentThumbUrl = computed(() => {
  const img = currentImage.value
  if (!img) return ''
  if (img.urlbase) return `https://www.bing.com${img.urlbase}_150x150.jpg`
  // Unsplash/Picsum 等源：缩宽度
  let u = img.fullUrl || img.uhdUrl || (img as unknown as { url?: string }).url
  if (!u) return ''
  if (u.includes('w=')) u = u.replace(/w=\d+/, 'w=320')
  else if (u.includes('unsplash') || u.includes('picsum')) u += (u.includes('?') ? '&' : '?') + 'w=320&q=60'
  return u
})

// 背景由 CSS 按 URL 直接加载。切图时只需恢复缩略图的错误状态。
watch(wallpaperUrl, () => {
  thumbError.value = false
})

async function handleReloadWallpaper() {
  try {
    await fetchWallpapers()
  } catch {
    // 刷新失败时保留现有壁纸或深色背景。
  }
}
</script>

<template>
  <div
    class="relative isolate flex min-h-svh flex-col overflow-hidden font-sans antialiased"
  >
    <!-- 背景：整屏 Bing 每日壁纸（Bing/Unsplash 失败时后面的渐变兜底自动可见） -->
    <!-- 壁纸没取到时露出的兜底渐变：三段必须都是不透明且够深的色。alpha 色标会透出 --background，
         亮色模式等于把白字压在白底上；直接用 --primary 则在暗色模式是一档亮天青（#33BEFF），
         白字压上去只有 2.11:1。这一层的文字全是白色的，所以中间色标走恒深的 --primary-deep。 -->
    <div
      class="absolute inset-0 -z-20 bg-gradient-to-br from-black via-primary-deep to-black"
    />
    <div
      class="absolute inset-0 -z-20 bg-cover bg-center bg-no-repeat transition-opacity duration-700"
      :style="wallpaperUrl ? { backgroundImage: `url(${wallpaperUrl})` } : {}"
    />
    <!-- 非常克制的暗角：只提升前景可读性，不改变壁纸本身观感 -->
    <div class="ed-auth-shade pointer-events-none absolute inset-0 -z-10" />

    <!-- 返回主页：左上角玻璃胶囊（与底部控件同质感，z-index 高于壁纸，hover 仅变色不变形） -->
    <NuxtLink
      to="/"
      class="absolute left-4 top-[max(1rem,env(safe-area-inset-top))] sm:left-5 sm:top-5 z-50 inline-flex items-center gap-2 rounded-full backdrop-blur-2xl saturate-[180%] bg-white/[0.08] border border-white/12 px-4 py-2 text-sm font-medium text-white/85 shadow-lg shadow-black/40 hover:bg-white/15 hover:border-white/20 hover:text-white transition-colors"
    >
      <ArrowLeft class="size-4" />
      {{ t('auth.backHome', '返回主页') }}
    </NuxtLink>

    <!-- 内容区：单栏居中（全尺寸都是居中，没有双栏） -->
    <div
      class="relative z-10 w-full flex flex-1 flex-col items-center justify-center px-4 pt-[calc(4.75rem+env(safe-area-inset-top))] gap-5 sm:px-5 sm:gap-7 lg:pt-20"
      :class="bingWallpaperEnabled ? 'pb-8 lg:pb-28' : 'pb-12'"
    >
      <!-- 彩色方形 Logo（仅图标，不带文字） + 标题 -->
      <NuxtLink
        to="/"
        class="group inline-flex items-center gap-2 sm:flex-col sm:gap-3 select-none"
      >
        <div class="relative">
          <div class="ed-auth-brand-glow absolute -inset-2.5 rounded-[18px] blur-xl transition-opacity group-hover:opacity-90" />
          <img
            src="/logo/rosetta-primary-icon.png"
            :alt="t('auth.logoAlt', 'Rosetta — 彩色方形 Logo')"
            width="56"
            height="56"
            class="relative size-10 sm:size-14 object-contain drop-shadow-[0_8px_30px_rgba(0,0,0,0.55)]"
          >
        </div>
        <div class="font-display text-[26px] md:text-3xl font-bold tracking-tight text-white drop-shadow-[0_2px_10px_rgba(0,0,0,0.55)]">
          Rosetta
        </div>
      </NuxtLink>

      <div class="text-center max-w-md">
        <h1 class="font-display text-2xl sm:text-3xl md:text-4xl font-bold text-white tracking-tight drop-shadow-[0_2px_12px_rgba(0,0,0,0.55)]">
          {{ heading }}
        </h1>
      </div>

      <!-- 亚克力毛玻璃登录表单 Card（无实边框版本：软玻璃质感，靠投影+渐变高光环+内阴影建立边界） -->
      <div class="w-full max-w-md relative">
        <!-- 外层柔和投影（贴近 Card 的黑色软阴影） -->
        <div
          class="ed-auth-card-shadow absolute inset-x-4 bottom-[-20px] top-[30%] rounded-[28px] blur-[36px] -z-10"
          aria-hidden="true"
        />
        <!-- 外层远距离投影（模拟悬浮于空气中的玻璃片） -->
        <div
          class="ed-auth-card-shadow-far absolute inset-x-1 bottom-[-30px] top-[20%] rounded-[28px] blur-[70px] -z-10"
          aria-hidden="true"
        />
        <div class="relative group">
          <!-- 顶部+左上的渐变高光环（替代实线 border，柔和有机） -->
          <div
            class="absolute inset-0 rounded-[28px] p-px"
            aria-hidden="true"
          >
            <div
              class="ed-auth-card-halo h-full w-full rounded-[27px] opacity-90"
            />
          </div>
          <!-- 真正的 Card 主体：无 border，靠多层阴影 + 内阴影 + 高光伪元素保持边界 -->
          <div
            class="ed-auth-card relative rounded-[27px] p-5 sm:p-7 md:p-8 text-white"
          >
            <div class="mb-5">
              <h2 class="font-display text-2xl font-semibold tracking-tight">
                {{ title }}
              </h2>
              <p class="mt-1 text-sm text-white/85 leading-relaxed">
                {{ description }}
              </p>
            </div>

            <!-- 错误提示：显式红（无实 border，靠背景+内阴影+顶部高光） -->
            <!-- 底色由主题皮肤 .ed-auth-alert 给，文字走 --error-on-scrim：这一层底图是任意壁纸，
                 --error 在亮色模式是压暗档（给白字用的），挂到深 scrim 上会读不出"报错"这一层。 -->
            <div
              v-if="errorMessage"
              role="alert"
              class="ed-auth-alert mb-5 rounded-xl text-error-on-scrim px-4 py-3 text-sm"
            >
              <div class="font-semibold">
                {{ t('auth.error') }}
              </div>
              <div class="mt-0.5 wrap-anywhere text-error-on-scrim/90">
                {{ errorMessage }}
              </div>
            </div>

            <slot />
          </div>
        </div>
      </div>
    </div>

    <!-- 底部：版权胶囊 + 切壁纸控件（与注册页/OOBE 一致） -->
    <div
      v-if="bingWallpaperEnabled || currentImage?.copyright"
      class="relative lg:absolute bottom-0 inset-x-0 z-40 flex flex-wrap items-center justify-center lg:justify-between gap-3 px-4 py-5 pb-[max(1.25rem,env(safe-area-inset-bottom))] md:p-6 md:pb-[max(1.5rem,env(safe-area-inset-bottom))] pointer-events-none"
    >
      <!-- Bing 版权 + 缩略图小预览。点击整张 meta 胶囊跳 Bing 官方搜索页，不提供下载按钮。 -->
      <a
        v-if="currentImage?.copyright"
        :href="getBingOfficialLink(currentImage)"
        target="_blank"
        rel="noopener noreferrer nofollow"
        class="pointer-events-auto group flex min-w-0 items-center gap-2 sm:gap-3 max-w-full sm:max-w-sm rounded-full backdrop-blur-2xl saturate-[180%] bg-black/40 border border-white/12 pr-4 pl-1.5 py-1.5 shadow-lg shadow-black/40 hover:bg-black/60 hover:border-white/20 transition-colors"
      >
        <span
          v-show="!thumbError"
          class="shrink-0 size-8 rounded-full overflow-hidden ring-1 ring-white/15"
          :title="currentImage?.title || 'Bing daily wallpaper'"
        >
          <img
            :src="currentThumbUrl"
            :alt="currentImage?.title || 'Bing wallpaper thumbnail'"
            width="32"
            height="32"
            class="size-full object-cover"
            loading="lazy"
            @error="thumbError = true"
          >
        </span>
        <span
          v-show="thumbError"
          class="shrink-0 size-8 rounded-full overflow-hidden ring-1 ring-white/15 bg-gradient-to-br from-primary-on-scrim/40 via-primary/30 to-transparent inline-flex items-center justify-center"
          :title="currentImage?.title || 'Bing daily wallpaper'"
        >
          <img
            src="/logo/rosetta-app-icon.png"
            alt="Rosetta"
            width="24"
            height="24"
            class="size-6 object-contain"
          >
        </span>
        <div class="flex items-center gap-2 min-w-0">
          <!-- Bing · Daily 徽标签：深底图上的胶囊，文字走主色亮档，底色用同色相低透明 -->
          <span class="shrink-0 text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-primary-on-scrim/20 text-primary-on-scrim border border-primary-on-scrim/35">
            Bing · Daily
          </span>
          <span class="truncate text-xs text-white/90">
            {{ currentImage?.copyright }}
          </span>
        </div>
      </a>

      <!-- 切壁纸控件：8 天内切换 + 刷新当前（站长关闭壁纸时整组不给可点外壳） -->
      <div
        v-if="bingWallpaperEnabled"
        class="pointer-events-auto flex items-center gap-1 rounded-full backdrop-blur-2xl saturate-[180%] bg-white/[0.08] border border-white/12 p-1 shadow-lg shadow-black/40"
      >
        <button
          type="button"
          class="size-10 sm:size-9 inline-flex items-center justify-center rounded-full text-white/85 hover:bg-white/15 disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
          :disabled="!canGoBackward || wallpaperLoading"
          :title="t('auth.prevDay', '上一天')"
          @click="selectDay(currentIdx + 1)"
        >
          <ChevronLeft class="size-[18px]" />
        </button>
        <span class="tabular-nums px-1.5 text-xs text-white/85 min-w-[48px] text-center">
          {{ Math.min(currentIdx + 1, totalDays) }} / {{ totalDays }}
        </span>
        <button
          type="button"
          class="size-10 sm:size-9 inline-flex items-center justify-center rounded-full text-white/85 hover:bg-white/15 disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
          :disabled="currentIdx === 0 || wallpaperLoading"
          :title="t('auth.nextDay', '下一天（越新）')"
          @click="selectDay(currentIdx - 1)"
        >
          <ChevronRight class="size-[18px]" />
        </button>
        <span
          class="mx-1 h-4 w-px bg-white/15"
          aria-hidden="true"
        />
        <button
          type="button"
          class="inline-flex min-h-10 sm:min-h-9 items-center gap-1.5 rounded-full text-white/85 hover:bg-white/15 px-2.5 py-1 text-xs transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
          :disabled="wallpaperLoading"
          :title="t('auth.refreshWallpaper', '刷新当前壁纸')"
          @click="handleReloadWallpaper"
        >
          <RefreshCw
            class="size-3.5"
            :class="{ 'animate-spin': wallpaperLoading }"
          />
          <span class="hidden sm:inline">{{ t('auth.switchWallpaper', '切换壁纸') }}</span>
        </button>
      </div>
    </div>
  </div>
</template>
