/** 文章详情的点赞数随 SSR 载荷渲染，点击成功后仅覆盖当前文章的显示值。 */
import { computed, ref, shallowRef, type Ref } from 'vue'
import { apiFetch } from '~~/composables/useApi'

interface LikeCounts {
  like_count?: number
  likes?: number
  likes_count?: number
}

type Article = LikeCounts & { id: number }
type LikeResult = LikeCounts & { liked?: boolean }

function readCount(value: LikeCounts | null | undefined) {
  return [value?.like_count, value?.likes, value?.likes_count].find(n => typeof n === 'number')
}

export function usePostLikes(post: Readonly<Ref<Article | null>>) {
  const submittingLike = ref(false)
  let readerVersion = 0
  const lastChange = shallowRef<{ article: Article, count: number, liked: boolean }>()
  // 首次取数在 setup 之后完成。渲染时直接读详情，换文章或刷新载荷后旧计数自动失效。
  const change = computed(() => lastChange.value?.article === post.value ? lastChange.value : undefined)
  const likeCount = computed(() => change.value?.count ?? readCount(post.value) ?? 0)
  const likedByMe = computed(() => change.value?.liked ?? false)

  function applyLikeSnapshot(article: Article, snapshot: unknown) {
    // 旧服务只返回 success/message。迟到的阅读记录响应不能覆盖用户刚刚点过的结果。
    if (article !== post.value || change.value || !snapshot || typeof snapshot !== 'object') return
    const { liked, likes_count: count } = snapshot as LikeResult
    if (typeof liked === 'boolean' && typeof count === 'number') {
      lastChange.value = { article, count, liked }
    }
  }

  function resetLikeState() {
    readerVersion++
    lastChange.value = undefined
  }

  async function handleLikePost() {
    const article = post.value
    if (!article?.id || submittingLike.value) return
    const reader = readerVersion
    submittingLike.value = true
    try {
      const raw = await apiFetch<LikeResult & { data?: LikeResult }>(
        `/blog/posts/${article.id}/like`, { method: 'POST' }
      )
      if (post.value !== article || reader !== readerVersion) return
      const payload = raw?.data ?? raw
      // 以服务端结果为准。仅旧版接口缺少状态或计数时，才根据本次操作推算。
      const liked = typeof payload?.liked === 'boolean' ? payload.liked : !likedByMe.value
      const count = readCount(payload) ?? Math.max(0, likeCount.value + (liked ? 1 : -1))
      lastChange.value = { article, count, liked }
    } catch {
      // apiFetch 已提示失败，保留原来的计数和状态。
    } finally {
      submittingLike.value = false
    }
  }

  return { likeCount, likedByMe, submittingLike, handleLikePost, applyLikeSnapshot, resetLikeState }
}
