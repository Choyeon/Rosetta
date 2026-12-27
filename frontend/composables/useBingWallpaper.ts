/** 登录与注册页共用的 Bing 壁纸。命中本地缓存时立即展示，后台刷新不阻塞表单。 */
import { bingProxyUrl } from '~~/lib/bing-image'

export interface BingImage {
  urlbase: string
  copyright: string
  copyrightlink: string
  title: string
  fullUrl: string
  uhdUrl: string
}

interface ProxyImage {
  url?: string
  urlbase?: string
  full_url?: string
  uhd_url?: string
  title?: string
  copyright?: string
  copyright_link?: string
}

const WALLPAPER_CACHE_KEY = 'bing_wallpaper_cache_v1'
const WALLPAPER_CACHE_TTL = 3600_000
const INDEX_KEY = 'bing_wallpaper_idx'
const DAYS = 8

export function useBingWallpaper() {
  // setup 时保存地址，后台刷新期间不再读取 Nuxt 上下文。
  const apiBase = useRuntimeConfig().public.apiBase || '/api'
  const images = shallowRef<BingImage[]>([])
  const loading = ref(false)
  const selected = ref(0)
  const currentIdx = computed(() => Math.min(selected.value, Math.max(0, images.value.length - 1)))
  const currentImage = computed(() => images.value[currentIdx.value] ?? null)
  const currentThumbUrl = computed(() => {
    const img = currentImage.value
    if (!img) return ''
    if (img.urlbase) return bingProxyUrl(`${img.urlbase}_150x150.jpg`, apiBase)
    return img.fullUrl || img.uhdUrl || ''
  })

  function selectDay(index: number) {
    if (!Number.isInteger(index) || index < 0 || index >= images.value.length) return
    selected.value = index
    if (import.meta.client) {
      try {
        localStorage.setItem(INDEX_KEY, String(index))
      } catch { /* 存储不可用时仍可在当前页切换 */ }
    }
  }

  function restoreCache() {
    if (!import.meta.client) return
    try {
      const saved = Number(localStorage.getItem(INDEX_KEY))
      if (Number.isInteger(saved) && saved >= 0 && saved < DAYS) selected.value = saved
      const raw = localStorage.getItem(WALLPAPER_CACHE_KEY)
      if (!raw) return
      const cached = JSON.parse(raw)
      if (Date.now() - cached.ts < WALLPAPER_CACHE_TTL && Array.isArray(cached.images)) {
        images.value = cached.images
      }
    } catch { /* 首次访问或缓存损坏时直接请求后端 */ }
  }

  async function refresh() {
    try {
      const data = await $fetch<{ images?: ProxyImage[] }>('/bing/wallpapers', {
        baseURL: apiBase,
        query: { n: DAYS, market: 'zh-CN' }
      })
      if (!data.images?.length) return
      const list = data.images.map(img => ({
        urlbase: img.urlbase || '',
        copyright: img.copyright || '',
        copyrightlink: img.copyright_link || '',
        title: img.title || '',
        fullUrl: bingProxyUrl(img.full_url || img.url || '', apiBase),
        uhdUrl: bingProxyUrl(img.uhd_url || '', apiBase)
      }))
      images.value = list
      if (import.meta.client) {
        try {
          localStorage.setItem(WALLPAPER_CACHE_KEY, JSON.stringify({ ts: Date.now(), images: list }))
        } catch { /* 存储已满时仍显示本次结果 */ }
      }
    } catch (error) {
      // 刷新失败保留现有壁纸。首次加载失败则显示外壳的渐变背景。
      console.warn('[bing-wallpaper] backend proxy unavailable', error)
    }
  }

  let pending: Promise<void> | undefined
  async function fetchWallpapers() {
    if (!images.value.length) restoreCache()
    pending ??= refresh().finally(() => {
      pending = undefined
      loading.value = false
    })
    if (!images.value.length) {
      loading.value = true
      await pending
    }
    return images.value
  }

  function getBingOfficialLink(img: BingImage | null) {
    // 本地缓存可能保留旧格式，版权信息损坏时不能阻断表单渲染。
    if (typeof img?.copyrightlink === 'string' && img.copyrightlink.startsWith('http')) return img.copyrightlink
    const title = typeof img?.title === 'string' ? img.title.trim() : ''
    return title ? `https://www.bing.com/search?q=${encodeURIComponent(title)}` : 'https://www.bing.com'
  }

  return { images, loading, currentIdx, currentImage, currentThumbUrl, selectDay, fetchWallpapers, getBingOfficialLink }
}
