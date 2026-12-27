<!--
  登录页（layout:false + ssr:false）：自带全屏外壳（不套 default 布局），极简/壁纸两分支由 ft.slug 现场判定。
  onMounted 顺序固定：ft.ensureLoaded() → 仅非极简分支拉 Bing 壁纸 → authStore.initialize()，
  已登录直接 navigateTo('/admin')，所以二次进入不会停在登录页。
  ?redirect 只接受站内绝对路径（拒 `//` 与 `/\` 协议相对写法），非法或缺失统一回落 /admin。
-->

<template>
  <div
    v-if="isMinimalAuth"
    class="ap-auth min-h-svh w-full bg-background text-foreground antialiased"
  >
    <!-- 极简主题纯纸面登录：结构类走 Tailwind 语义 token，装饰（衬线标题、
         hairline、方角按钮）由 themes/astro-paper-inspired/style.css 的
         public-auth 守卫段落消费 .ap-auth-* 类 -->
    <div class="mx-auto flex min-h-svh w-full max-w-[420px] flex-col justify-center px-5 py-14">
      <div class="mb-10 text-center">
        <NuxtLink
          to="/"
          class="ap-auth-brand inline-block text-2xl font-bold tracking-tight"
        >
          Rosetta
        </NuxtLink>
        <h1 class="ap-auth-title mt-8 text-3xl font-semibold tracking-tight">
          {{ t('auth.welcomeBack') }}
        </h1>
        <p class="mt-2 text-sm leading-relaxed text-muted-foreground">
          {{ t('auth.loginDesc', '使用账号进入后台管理或访问站点的更多功能。') }}
        </p>
      </div>

      <div
        v-if="errorMessage"
        role="alert"
        class="ap-auth-alert wrap-anywhere mb-6 px-4 py-3 text-sm"
      >
        <div class="font-semibold">
          {{ t('auth.error') }}
        </div>
        <div class="mt-0.5 opacity-95">
          {{ errorMessage }}
        </div>
      </div>

      <form
        class="flex flex-col gap-5"
        @submit.prevent="handleLogin"
      >
        <div class="flex flex-col gap-2">
          <label
            for="username"
            class="ap-auth-label block text-sm font-medium"
          >{{ t('auth.usernameOrEmail') }}</label>
          <input
            id="username"
            v-model="form.username"
            type="text"
            autocomplete="username"
            :placeholder="t('auth.usernamePlaceholder')"
            class="ap-auth-input block h-11 w-full bg-transparent px-3 text-base"
          >
        </div>

        <div class="flex flex-col gap-2">
          <label
            for="password"
            class="ap-auth-label block text-sm font-medium"
          >{{ t('auth.password') }}</label>
          <div class="relative">
            <input
              id="password"
              v-model="form.password"
              :type="showPassword ? 'text' : 'password'"
              autocomplete="current-password"
              :placeholder="t('auth.passwordPlaceholder')"
              class="ap-auth-input block h-11 w-full bg-transparent px-3 pr-11 text-base"
            >
            <AuthPasswordToggle
              v-model="showPassword"
              minimal
              aria-controls="password"
            />
          </div>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2">
          <label class="inline-flex cursor-pointer select-none items-center gap-2 text-sm">
            <input
              v-model="form.rememberMe"
              type="checkbox"
              class="ap-auth-check size-4"
            >
            <span class="text-muted-foreground">{{ t('auth.rememberMe') }}</span>
          </label>
          <NuxtLink
            to="/forgot-password"
            class="text-sm text-muted-foreground transition-colors hover:text-primary"
          >
            {{ t('auth.forgotPassword') }}
          </NuxtLink>
        </div>

        <button
          type="submit"
          class="ap-auth-submit mt-2 inline-flex h-11 w-full items-center justify-center gap-2 text-sm font-semibold transition-opacity disabled:cursor-not-allowed disabled:opacity-60"
          :disabled="loading || lockSeconds > 0"
        >
          <Loader2
            v-if="loading"
            class="size-4 animate-spin"
          />
          {{ loading ? t('auth.loggingIn') : t('auth.login') }}
        </button>
      </form>

      <div class="mt-8 flex items-center justify-center text-sm">
        <span class="text-muted-foreground">{{ t('auth.noAccount') }}</span>
        <NuxtLink
          to="/register"
          class="ap-auth-link ml-1.5 font-semibold"
        >
          {{ t('auth.goRegister') }}
        </NuxtLink>
      </div>

      <div class="mt-10 text-center">
        <NuxtLink
          to="/"
          class="ap-auth-link inline-flex items-center gap-1.5 text-sm text-muted-foreground"
        >
          <ArrowLeft class="size-3.5" />
          {{ t('auth.backHome', '返回主页') }}
        </NuxtLink>
      </div>
    </div>
  </div>

  <AuthWallpaperShell
    v-else
    :heading="t('auth.welcomeBack')"
    :title="t('auth.login')"
    :description="t('auth.loginDesc', '使用账号进入后台管理或访问站点的更多功能。')"
    :error-message="errorMessage"
    :bing-wallpaper-enabled="bingWallpaperEnabled"
    :wallpaper="wallpaper"
  >
    <form
      class="flex flex-col gap-4"
      @submit.prevent="handleLogin"
    >
      <div class="flex flex-col gap-2">
        <label
          for="username"
          class="block text-sm font-medium text-white/85"
        >{{ t('auth.usernameOrEmail') }}</label>
        <div class="relative">
          <Mail class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-white/75" />
          <input
            id="username"
            v-model="form.username"
            type="text"
            autocomplete="username"
            :placeholder="t('auth.usernamePlaceholder')"
            class="ed-auth-glass block w-full h-11 rounded-lg pl-10 pr-3.5 text-white placeholder:text-white/70 backdrop-blur-md transition-all"
          >
        </div>
      </div>

      <div class="flex flex-col gap-2">
        <label
          for="password"
          class="block text-sm font-medium text-white/85"
        >{{ t('auth.password') }}</label>
        <div class="relative">
          <ShieldCheck class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-white/75" />
          <input
            id="password"
            v-model="form.password"
            :type="showPassword ? 'text' : 'password'"
            autocomplete="current-password"
            :placeholder="t('auth.passwordPlaceholder')"
            class="ed-auth-glass block w-full h-11 rounded-lg pl-10 pr-11 text-white placeholder:text-white/70 backdrop-blur-md transition-all"
          >
          <AuthPasswordToggle
            v-model="showPassword"
            aria-controls="password"
          />
        </div>
      </div>

      <!-- 记住我 / 忘记密码 -->
      <div class="flex justify-between items-center pt-1">
        <label class="inline-flex items-center gap-2 cursor-pointer select-none">
          <span
            class="relative inline-flex items-center justify-center size-[18px] rounded-[6px] transition-colors has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-white"
            :class="form.rememberMe ? 'ed-auth-check-checked' : 'ed-auth-glass'"
          >
            <input
              v-model="form.rememberMe"
              type="checkbox"
              class="absolute inset-0 opacity-0 cursor-pointer"
            >
            <svg
              v-if="form.rememberMe"
              xmlns="http://www.w3.org/2000/svg"
              viewBox="0 0 24 24"
              fill="none"
              stroke="white"
              stroke-width="3.2"
              stroke-linecap="round"
              stroke-linejoin="round"
              class="size-3.5 drop-shadow-[0_1px_1px_rgba(0,0,0,0.35)]"
            >
              <polyline points="20 6 9 17 4 12" />
            </svg>
          </span>
          <span class="text-sm text-white/80">{{ t('auth.rememberMe') }}</span>
        </label>
        <NuxtLink
          to="/forgot-password"
          class="text-sm text-white/80 transition-colors hover:text-white"
        >
          {{ t('auth.forgotPassword') }}
        </NuxtLink>
      </div>

      <!-- 登录按钮：主色亮档底 + 黑字，深底图上既跳字又保对比 -->
      <button
        type="submit"
        class="ed-auth-submit relative mt-2 w-full h-11 rounded-lg font-semibold text-black bg-primary-on-scrim hover:bg-primary-on-scrim/90 active:bg-primary-on-scrim/85 transition-all disabled:opacity-60 disabled:cursor-not-allowed inline-flex items-center justify-center gap-2"
        :disabled="loading || lockSeconds > 0"
      >
        <Loader2
          v-if="loading"
          class="size-4 animate-spin"
        />
        {{ loading ? t('auth.loggingIn') : t('auth.login') }}
      </button>
    </form>

    <!-- 注册跳转（无实 border-t：用渐变透明分隔条） -->
    <div class="mt-6 flex flex-col items-center justify-center text-sm">
      <div
        class="ed-auth-divider mb-4 w-full h-px opacity-80"
        aria-hidden="true"
      />
      <div class="flex flex-wrap items-center justify-center gap-y-1">
        <span class="text-white/85">{{ t('auth.noAccount') }}</span>
        <NuxtLink
          to="/register"
          class="ml-1.5 font-semibold text-primary-on-scrim hover:text-white underline-offset-2 hover:underline transition-colors"
        >
          {{ t('auth.goRegister') }}
        </NuxtLink>
      </div>
    </div>
  </AuthWallpaperShell>
</template>

<script setup lang="ts">
import { useAuthStore } from '~~/stores/auth'
import type { AuthLoginError } from '~~/stores/auth'
import { useI18n } from 'vue-i18n'
import AuthPasswordToggle from '~~/components/AuthPasswordToggle.vue'
import AuthWallpaperShell from '~~/components/AuthWallpaperShell.vue'
import { useBingWallpaper } from '~~/composables/useBingWallpaper'
import {
  ArrowLeft,
  Mail,
  ShieldCheck,
  Loader2
} from '@lucide/vue'

definePageMeta({ layout: false, ssr: false })
// robots.txt 的 Disallow 挡不住收录（抓不到就读不到 meta），入索引闸门必须页面自带。
useNoindexPage()

const route = useRoute()
const { t } = useI18n()
const authStore = useAuthStore()

// 极简主题激活时切换到纯纸面登录分支（判定走 ft.isMinimal，由 manifest tags 派生）
const ft = useFrontendTheme()
const isMinimalAuth = computed(() => ft.isMinimal.value)

// Bing 壁纸开关唯一来源是 /api/config 的 enable_bing_wallpaper（OOBE 第 4 步写入）。
// 缺省视为开启：老站点没有写过这一项，读不到并不表示用户把它关了。
const site = useSite()
const bingWallpaperEnabled = computed(() => site.state.value.publicConfig?.enable_bing_wallpaper !== false)

const form = reactive({
  username: '',
  password: '',
  rememberMe: false
})

const loading = ref(false)
const errorMessage = ref('')
const showPassword = ref(false)
const toast = useToast()

// 423 ACCOUNT_LOCKED 倒计时：后端在响应体返回 retry_after_seconds，前端据此展示真实
// 剩余秒数并在锁定期间禁用提交（契约见 backend/docs/error_codes.md 限流段）。
const lockSeconds = ref(0)
let lockTimer: ReturnType<typeof setInterval> | null = null
const stopLockCountdown = () => {
  if (lockTimer !== null) {
    clearInterval(lockTimer)
    lockTimer = null
  }
}
const startLockCountdown = (seconds: number, expiredMessage: string) => {
  stopLockCountdown()
  lockSeconds.value = seconds
  errorMessage.value = t('auth.accountLocked', { seconds })
  lockTimer = setInterval(() => {
    if (lockSeconds.value <= 1) {
      lockSeconds.value = 0
      stopLockCountdown()
      errorMessage.value = expiredMessage
    } else {
      lockSeconds.value -= 1
      errorMessage.value = t('auth.accountLocked', { seconds: lockSeconds.value })
    }
  }, 1000)
}
onUnmounted(stopLockCountdown)

/** 仅接受站内相对路径：以单个 '/' 开头，排除 '//'（协议相对）与 '/\' */
const safeRedirect = (raw: unknown): string => {
  if (typeof raw !== 'string') return '/admin'
  if (!raw.startsWith('/') || raw.startsWith('//') || raw.startsWith('/\\')) return '/admin'
  return raw
}

// ── Bing 每日壁纸：复用已验证可用的 useBingWallpaper（后端代理→直连→Unsplash 三重兜底）
const wallpaper = useBingWallpaper()

// 首次进入拉取（ssr:false，客户端拉即可）
onMounted(async () => {
  // 先确定主题归属与站点配置：极简激活、或站长关掉 Bing 壁纸时都跳过拉取
  await site.ensureLoaded()
  if (!isMinimalAuth.value && bingWallpaperEnabled.value) {
    try {
      await wallpaper.fetchWallpapers()
    } catch {
      /* composable 内部已经做了兜底 */
    }
  }

  // 登录态检查
  await authStore.initialize()
  if (authStore.isAuthenticated) {
    navigateTo('/admin')
  }
})

// ── 登录 ──────────────────────────────────────────────────────
const handleLogin = async () => {
  if (!form.username.trim() || !form.password) {
    toast.error(t('auth.fillRequired', '请填写用户名和密码'))
    return
  }
  loading.value = true
  errorMessage.value = ''
  try {
    await authStore.login(form.username.trim(), form.password)
    navigateTo(safeRedirect(route.query.redirect))
  } catch (error) {
    const e = error as Partial<AuthLoginError>
    const seconds = typeof e?.retryAfterSeconds === 'number' ? e.retryAfterSeconds : 0
    if (seconds > 0) {
      startLockCountdown(seconds, e?.message || t('auth.loginFailed', '登录失败'))
    } else {
      errorMessage.value = error instanceof Error ? error.message : t('auth.loginFailed', '登录失败')
    }
  } finally {
    loading.value = false
  }
}
</script>
