<!--
  注册页（layout:false + ssr:false）：与 login.vue 同一套双分支外壳（极简纸面 / Bing 壁纸玻璃卡），
  onMounted 同样是 ensureLoaded() 决定拉不拉壁纸，再 authStore.initialize() 判已登录跳 /admin。
  后端 register 需要 username 而表单没有该字段：由 deriveUsername 取 email @ 前缀（清洗后 ≥2 位），
  退化用昵称（允许中日韩字符），两者都拿不到合法值时报错而不是回退邮箱原文。
  成功只 toast + navigateTo('/login')：不自动登录、也不消费 ?redirect（与登录页不对称是有意的）。
-->

<template>
  <div
    v-if="isMinimalAuth"
    class="ap-auth min-h-svh w-full bg-background text-foreground antialiased"
  >
    <!-- 极简主题纯纸面注册：装饰样式由 style.css public-auth 守卫段落消费 .ap-auth-* 类 -->
    <div class="mx-auto flex min-h-svh w-full max-w-[420px] flex-col justify-center px-5 py-14">
      <div class="mb-10 text-center">
        <NuxtLink
          to="/"
          class="ap-auth-brand inline-block text-2xl font-bold tracking-tight"
        >
          Rosetta
        </NuxtLink>
        <h1 class="ap-auth-title mt-8 text-3xl font-semibold tracking-tight">
          {{ t('auth.joinUs') }}
        </h1>
        <p class="mt-2 text-sm leading-relaxed text-muted-foreground">
          {{ t('auth.registerDesc', '创建你的 Rosetta 账户，解锁更多站点功能。') }}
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
        @submit.prevent="handleRegister"
      >
        <div class="flex flex-col gap-2">
          <label
            for="nickname"
            class="ap-auth-label block text-sm font-medium"
          >{{ t('auth.nickname') }}</label>
          <input
            id="nickname"
            v-model="form.name"
            type="text"
            autocomplete="nickname"
            :placeholder="t('auth.nicknamePlaceholder')"
            class="ap-auth-input block h-11 w-full bg-transparent px-3 text-base"
          >
        </div>

        <div class="flex flex-col gap-2">
          <label
            for="email"
            class="ap-auth-label block text-sm font-medium"
          >{{ t('auth.email') }}</label>
          <input
            id="email"
            v-model="form.email"
            type="email"
            autocomplete="email"
            :placeholder="t('auth.emailPlaceholder')"
            class="ap-auth-input block h-11 w-full bg-transparent px-3 text-base"
          >
        </div>

        <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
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
                autocomplete="new-password"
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

          <div class="flex flex-col gap-2">
            <label
              for="confirmPassword"
              class="ap-auth-label block text-sm font-medium"
            >{{ t('auth.confirmPassword') }}</label>
            <div class="relative">
              <input
                id="confirmPassword"
                v-model="form.confirmPassword"
                :type="showConfirmPassword ? 'text' : 'password'"
                autocomplete="new-password"
                :placeholder="t('auth.confirmPasswordPlaceholder')"
                class="ap-auth-input block h-11 w-full bg-transparent px-3 pr-11 text-base"
              >
              <AuthPasswordToggle
                v-model="showConfirmPassword"
                minimal
                aria-controls="confirmPassword"
              />
            </div>
          </div>
        </div>

        <div class="flex items-start gap-2.5">
          <input
            id="agreeTermsLabel"
            v-model="form.agreeTerms"
            type="checkbox"
            class="ap-auth-check mt-0.5 size-4 shrink-0 cursor-pointer"
          >
          <label
            for="agreeTermsLabel"
            class="cursor-pointer select-none text-sm leading-normal text-muted-foreground"
          >
            {{ t('auth.agreeTermsPrefix', '我已阅读并同意') }}
            <NuxtLink
              v-if="hasConsentDoc('terms')"
              :to="localeHref('/terms')"
              class="ap-auth-link mx-1 font-semibold underline underline-offset-2"
            >
              {{ t('auth.terms', '服务条款') }}
            </NuxtLink>
            <span
              v-else
              class="ap-auth-link mx-1 font-semibold"
            >{{ t('auth.terms', '服务条款') }}</span>
            {{ t('auth.agreeTermsAnd', '与') }}
            <NuxtLink
              v-if="hasConsentDoc('privacy')"
              :to="localeHref('/privacy')"
              class="ap-auth-link mx-1 font-semibold underline underline-offset-2"
            >
              {{ t('auth.privacy', '隐私政策') }}
            </NuxtLink>
            <span
              v-else
              class="ap-auth-link mx-1 font-semibold"
            >{{ t('auth.privacy', '隐私政策') }}</span>
          </label>
        </div>

        <button
          type="submit"
          class="ap-auth-submit mt-2 inline-flex h-11 w-full items-center justify-center gap-2 text-sm font-semibold transition-opacity disabled:cursor-not-allowed disabled:opacity-60"
          :disabled="loading || !isFormValid"
        >
          <Loader2
            v-if="loading"
            class="size-4 animate-spin"
          />
          {{ loading ? t('auth.registering', '正在创建账户…') : t('auth.createAccount', '创建账户') }}
        </button>
      </form>

      <div class="mt-8 flex items-center justify-center text-sm">
        <span class="text-muted-foreground">{{ t('auth.hasAccount', '已有账户？') }}</span>
        <NuxtLink
          to="/login"
          class="ap-auth-link ml-1.5 font-semibold"
        >
          {{ t('auth.goLogin') }}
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
    :heading="t('auth.joinUs')"
    :title="t('auth.register')"
    :description="t('auth.registerDesc', '创建你的 Rosetta 账户，解锁更多站点功能。')"
    :error-message="errorMessage"
    :bing-wallpaper-enabled="bingWallpaperEnabled"
    :wallpaper="wallpaper"
  >
    <form
      class="flex flex-col gap-4"
      @submit.prevent="handleRegister"
    >
      <!-- 昵称 -->
      <div class="flex flex-col gap-2">
        <label
          for="nickname"
          class="block text-sm font-medium text-white/85"
        >{{ t('auth.nickname') }}</label>
        <div class="relative">
          <UserRound class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-white/75" />
          <input
            id="nickname"
            v-model="form.name"
            type="text"
            autocomplete="nickname"
            :placeholder="t('auth.nicknamePlaceholder')"
            class="ed-auth-glass block w-full h-11 rounded-lg pl-10 pr-3.5 text-white placeholder:text-white/70 backdrop-blur-md transition-all"
          >
        </div>
      </div>

      <!-- 邮箱 + 用户名 -->
      <div class="flex flex-col gap-2">
        <label
          for="email"
          class="block text-sm font-medium text-white/85"
        >{{ t('auth.email') }}</label>
        <div class="relative">
          <Mail class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-white/75" />
          <input
            id="email"
            v-model="form.email"
            type="email"
            autocomplete="email"
            :placeholder="t('auth.emailPlaceholder')"
            class="ed-auth-glass block w-full h-11 rounded-lg pl-10 pr-3.5 text-white placeholder:text-white/70 backdrop-blur-md transition-all"
          >
        </div>
      </div>

      <!-- 密码 + 确认密码：双列（md 以上双列，小屏单列） -->
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3 md:gap-4">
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
              autocomplete="new-password"
              :placeholder="t('auth.passwordPlaceholder')"
              class="ed-auth-glass block w-full h-11 rounded-lg pl-10 pr-11 text-white placeholder:text-white/70 backdrop-blur-md transition-all"
            >
            <AuthPasswordToggle
              v-model="showPassword"
              aria-controls="password"
            />
          </div>
        </div>

        <div class="flex flex-col gap-2">
          <label
            for="confirmPassword"
            class="block text-sm font-medium text-white/85"
          >{{ t('auth.confirmPassword') }}</label>
          <div class="relative">
            <CheckCircle2 class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-white/75" />
            <input
              id="confirmPassword"
              v-model="form.confirmPassword"
              :type="showConfirmPassword ? 'text' : 'password'"
              autocomplete="new-password"
              :placeholder="t('auth.confirmPasswordPlaceholder')"
              class="ed-auth-glass block w-full h-11 rounded-lg pl-10 pr-11 text-white placeholder:text-white/70 backdrop-blur-md transition-all"
            >
            <AuthPasswordToggle
              v-model="showConfirmPassword"
              aria-controls="confirmPassword"
            />
          </div>
        </div>
      </div>

      <!-- 同意条款（登录页 记住我 同等视觉层次） -->
      <div class="flex items-start gap-2.5 pt-1">
        <label
          class="relative inline-flex items-center justify-center size-[18px] mt-0.5 rounded-[6px] transition-colors has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-white shrink-0 cursor-pointer"
          :class="form.agreeTerms ? 'ed-auth-check-checked' : 'ed-auth-glass'"
        >
          <input
            id="agreeTermsLabel"
            v-model="form.agreeTerms"
            type="checkbox"
            class="absolute inset-0 opacity-0 cursor-pointer"
          >
          <svg
            v-if="form.agreeTerms"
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
        </label>
        <label
          for="agreeTermsLabel"
          class="text-sm leading-normal cursor-pointer text-white/75 select-none"
        >
          {{ t('auth.agreeTermsPrefix', '我已阅读并同意') }}
          <NuxtLink
            v-if="hasConsentDoc('terms')"
            :to="localeHref('/terms')"
            class="mx-1 font-semibold text-primary-on-scrim hover:text-white hover:underline underline-offset-2 cursor-pointer transition-colors"
          >
            {{ t('auth.terms', '服务条款') }}
          </NuxtLink>
          <span
            v-else
            class="mx-1 font-semibold text-primary-on-scrim hover:text-white hover:underline underline-offset-2 cursor-pointer transition-colors"
          >{{ t('auth.terms', '服务条款') }}</span>
          {{ t('auth.agreeTermsAnd', '与') }}
          <NuxtLink
            v-if="hasConsentDoc('privacy')"
            :to="localeHref('/privacy')"
            class="mx-1 font-semibold text-primary-on-scrim hover:text-white hover:underline underline-offset-2 cursor-pointer transition-colors"
          >
            {{ t('auth.privacy', '隐私政策') }}
          </NuxtLink>
          <span
            v-else
            class="mx-1 font-semibold text-primary-on-scrim hover:text-white hover:underline underline-offset-2 cursor-pointer transition-colors"
          >{{ t('auth.privacy', '隐私政策') }}</span>
        </label>
      </div>

      <!-- 注册按钮：主色亮档底 + 黑字，深底图上既跳字又保对比 -->
      <button
        type="submit"
        class="ed-auth-submit relative mt-2 w-full h-11 rounded-lg font-semibold text-black bg-primary-on-scrim hover:bg-primary-on-scrim/90 active:bg-primary-on-scrim/85 transition-all disabled:opacity-60 disabled:cursor-not-allowed inline-flex items-center justify-center gap-2"
        :disabled="loading || !isFormValid"
      >
        <Loader2
          v-if="loading"
          class="size-4 animate-spin"
        />
        {{ loading ? t('auth.registering', '正在创建账户…') : t('auth.createAccount', '创建账户') }}
      </button>
    </form>

    <!-- 登录跳转（无实 border-t：用渐变透明分隔条） -->
    <div class="mt-6 flex flex-col items-center justify-center text-sm">
      <div
        class="ed-auth-divider mb-4 w-full h-px opacity-80"
        aria-hidden="true"
      />
      <div class="flex flex-wrap items-center justify-center gap-y-1">
        <span class="text-white/85">{{ t('auth.hasAccount', '已有账户？') }}</span>
        <NuxtLink
          to="/login"
          class="ml-1.5 font-semibold text-primary-on-scrim hover:text-white underline-offset-2 hover:underline transition-colors"
        >
          {{ t('auth.goLogin') }}
        </NuxtLink>
      </div>
    </div>
  </AuthWallpaperShell>
</template>

<script setup lang="ts">
import { useAuthStore } from '~~/stores/auth'
import { useI18n } from 'vue-i18n'
import AuthPasswordToggle from '~~/components/AuthPasswordToggle.vue'
import AuthWallpaperShell from '~~/components/AuthWallpaperShell.vue'
import { useBingWallpaper } from '~~/composables/useBingWallpaper'
import {
  ArrowLeft,
  Mail,
  ShieldCheck,
  UserRound,
  CheckCircle2,
  Loader2
} from '@lucide/vue'

definePageMeta({ layout: false, ssr: false })
// 见 login.vue 同一口径：登录/注册页自带 noindex。
useNoindexPage()

const { t } = useI18n()
const { localeHref } = useLocaleLink()
const authStore = useAuthStore()
const toast = useToast()
const site = useSite()

// 极简主题激活时切换到纯纸面注册分支（判定走 ft.isMinimal，由 manifest tags 派生）
const ft = useFrontendTheme()
const isMinimalAuth = computed(() => ft.isMinimal.value)

// Bing 壁纸开关唯一来源是 /api/config 的 enable_bing_wallpaper（OOBE 第 4 步写入）。
// 缺省视为开启：老站点没有写过这一项，读不到并不表示用户把它关了。
const bingWallpaperEnabled = computed(() => site.state.value.publicConfig?.enable_bing_wallpaper !== false)

const form = reactive({
  name: '',
  email: '',
  password: '',
  confirmPassword: '',
  agreeTerms: false
})

const loading = ref(false)
const errorMessage = ref('')
const showPassword = ref(false)
const showConfirmPassword = ref(false)

// 「服务条款 / 隐私政策」不是内建页：正文由站长在后台创建的独立页提供（slug 为 terms / privacy，
// 走顶级 catchall 渲染）。只有该页已发布才渲染成链接——指向一个 404 比不可点更糟；
// 列表取不到（后端不可达 / 两页都没建）时保持纯文本，「同意」这一步照常可用。
const consentDocSlugs = ref<Set<string>>(new Set())
const hasConsentDoc = (slug: string) => consentDocSlugs.value.has(slug)

async function loadConsentDocs() {
  const res = await silentApiFetch<{ items?: { slug?: string }[] }>('/pages', { query: { page_size: 100 } })
  const items = res?.items ?? []
  consentDocSlugs.value = new Set(items.map(it => it.slug).filter((s): s is string => !!s))
}

const isFormValid = computed(() => {
  const username = deriveUsername(form.email, form.name)
  return (
    !!username
    && /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(form.email.trim())
    && form.password.length >= 6
    && form.password === form.confirmPassword
    && form.agreeTerms
  )
})

/**
 * 从 email 或 nickname 派生出用户名（authStore.register 需要 username != email）。
 * 优先 email@前部分；若 email 前缀无效（纯特殊字符等）则退化为 cleaned nickname；
 * 两者都无法得到合法用户名时返回空字符串。
 */
function deriveUsername(email: string, nickname: string): string {
  const at = email.indexOf('@')
  if (at > 0) {
    const prefix = email.slice(0, at).trim().replace(/[^a-zA-Z0-9_.-]/g, '')
    if (prefix.length >= 2) return prefix.toLowerCase()
  }
  const cleaned = nickname.trim().replace(/[^a-zA-Z0-9\u4e00-\u9fa5_.-]/g, '')
  if (cleaned.length >= 2) return cleaned
  return ''
}

// ── Bing 每日壁纸：复用已验证可用的 useBingWallpaper（后端代理→直连→Unsplash 三重兜底）
const wallpaper = useBingWallpaper()

// 首次进入拉取（ssr:false，客户端拉即可）
onMounted(async () => {
  // 同意条款的落地页是否存在：独立请求，不阻塞下面的站点配置/壁纸/登录态链路
  void loadConsentDocs()
  // 先取站点配置（含主题归属与 Bing 壁纸开关）：极简分支或站长关闭壁纸时都跳过拉取
  await site.ensureLoaded()
  if (!isMinimalAuth.value && bingWallpaperEnabled.value) {
    try {
      await wallpaper.fetchWallpapers()
    } catch {
      /* composable 内部已经做了兜底 */
    }
  }

  // 登录态检查：已登录则直接跳回后台
  await authStore.initialize()
  if (authStore.isAuthenticated) {
    navigateTo('/admin')
    return
  }

  // 站点关闭注册时这里没有可用表单：直接送回登录页，而不是让用户填完再吃 403
  await site.ensureLoaded()
  if (!site.features.value.enable_registration) {
    toast.warning(t('auth.registerClosed', '站点已关闭注册，请使用已有账号登录。'))
    navigateTo(localeHref('/login'))
  }
})

// ── 注册 ──────────────────────────────────────────────────────
const handleRegister = async () => {
  if (!form.name.trim() || !form.email.trim() || !form.password || !form.confirmPassword) {
    toast.error(t('auth.fillRequired', '请填写所有必填项'))
    return
  }
  if (form.password !== form.confirmPassword) {
    errorMessage.value = t('auth.passwordMismatch', '两次输入的密码不一致')
    return
  }
  if (form.password.length < 6) {
    errorMessage.value = t('auth.passwordTooShort', '密码至少 6 位')
    return
  }
  if (!form.agreeTerms) {
    toast.error(t('auth.pleaseAgreeTerms', '请先勾选同意服务条款与隐私政策'))
    return
  }

  const username = deriveUsername(form.email, form.name)
  if (!username) {
    errorMessage.value = t('auth.cannotDeriveUsername', '无法从邮箱/昵称派生出合法用户名')
    return
  }

  loading.value = true
  errorMessage.value = ''

  try {
    // authStore.register(username, email, password, nickname)
    await authStore.register(username, form.email.trim(), form.password, form.name.trim())
    toast.success(t('auth.registerSuccess', '账户创建成功，请使用新账户登录'))
    navigateTo(localeHref('/login'))
  } catch (error) {
    errorMessage.value = error instanceof Error ? error.message : t('auth.registerFailed', '注册失败，请稍后重试')
  } finally {
    loading.value = false
  }
}
</script>
