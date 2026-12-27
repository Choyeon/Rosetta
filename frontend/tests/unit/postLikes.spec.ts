/** 覆盖文章详情从服务端异步取数到客户端点赞的状态切换。 */
import { defineComponent, h, shallowRef } from 'vue'
import { renderToString } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { apiFetch } from '~~/composables/useApi'
import { usePostLikes } from '~~/composables/usePostLikes'

vi.mock('~~/composables/useApi', () => ({ apiFetch: vi.fn() }))
const request = vi.mocked(apiFetch)

describe('文章详情点赞', () => {
  beforeEach(() => {
    request.mockReset()
  })

  it('初始化后才返回的点赞数出现在服务端首屏，和直接读载荷一致', async () => {
    const article = { id: 1, likes_count: 100 }
    const component = defineComponent({
      async setup() {
        const post = shallowRef<typeof article | null>(null)
        const { likeCount } = usePostLikes(post)
        post.value = await Promise.resolve(article)
        return () => h('button', likeCount.value > 0 ? String(likeCount.value) : '')
      }
    })
    expect(await renderToString(component)).toBe('<button>100</button>')
    expect(usePostLikes(shallowRef(article)).likeCount.value).toBe(100)
    expect(request).not.toHaveBeenCalled()
  })

  it('成功后更新计数，失败保持原值，取消后恢复且不修改文章载荷', async () => {
    const post = shallowRef({ id: 7, likes_count: 0 })
    const state = usePostLikes(post)
    request.mockResolvedValue({ success: true })
    await state.handleLikePost()
    expect(request).toHaveBeenCalledWith('/blog/posts/7/like', { method: 'POST' })
    expect(state.likeCount.value).toBe(1)
    expect(state.likedByMe.value).toBe(true)
    expect(post.value.likes_count).toBe(0)
    request.mockRejectedValueOnce(new Error('offline'))
    await state.handleLikePost()
    expect(state.likeCount.value).toBe(1)
    expect(state.submittingLike.value).toBe(false)
    await state.handleLikePost()
    expect(state.likeCount.value).toBe(0)
    expect(state.likedByMe.value).toBe(false)
  })

  it('兼容旧计数键和带计数的响应，刷新后读取最新详情', async () => {
    const post = shallowRef({ id: 1, likes: 3 })
    const state = usePostLikes(post)
    expect(state.likeCount.value).toBe(3)
    request.mockResolvedValueOnce({ data: { liked: true, like_count: 8 } })
    await state.handleLikePost()
    expect(state.likeCount.value).toBe(8)
    request.mockResolvedValueOnce({ liked: false, likes: 0 })
    await state.handleLikePost()
    expect(state.likeCount.value).toBe(0)
    post.value = { id: 1, likes: 9 }
    expect(state.likeCount.value).toBe(9)
  })

  it('重新进入已点赞的文章时，首次点击按服务端的取消结果显示', async () => {
    const state = usePostLikes(shallowRef({ id: 1, likes_count: 100 }))
    request.mockResolvedValueOnce({ success: true, liked: false, likes_count: 99 })
    await state.handleLikePost()
    expect(state.likedByMe.value).toBe(false)
    expect(state.likeCount.value).toBe(99)
  })

  it('用登录态快照校准缓存计数，迟到的快照不会覆盖点击或串到下一篇', async () => {
    const article = { id: 1, likes_count: 100 }
    const post = shallowRef(article)
    const state = usePostLikes(post)
    const snapshot = { liked: true, likes_count: 101 }
    state.applyLikeSnapshot(article, { success: true })
    expect(state.likeCount.value).toBe(100)
    state.applyLikeSnapshot(article, snapshot)
    expect(state.likeCount.value).toBe(101)
    expect(state.likedByMe.value).toBe(true)
    expect(request).not.toHaveBeenCalled()
    request.mockResolvedValueOnce({ liked: false, likes_count: 100 })
    await state.handleLikePost()
    state.applyLikeSnapshot(article, snapshot)
    expect(state.likeCount.value).toBe(100)
    expect(state.likedByMe.value).toBe(false)
    state.resetLikeState()
    state.applyLikeSnapshot(article, snapshot)
    expect(state.likedByMe.value).toBe(true)
    state.resetLikeState()
    expect(state.likedByMe.value).toBe(false)
    post.value = { id: 2, likes_count: 8 }
    state.applyLikeSnapshot(article, snapshot)
    expect(state.likeCount.value).toBe(8)
  })

  it('退出后不再应用上一个读者迟到的点赞响应', async () => {
    const state = usePostLikes(shallowRef({ id: 1, likes_count: 8 }))
    request.mockResolvedValueOnce({ liked: true, likes_count: 9 })
    const pending = state.handleLikePost()
    state.resetLikeState()
    await pending
    expect(state.likeCount.value).toBe(8)
    expect(state.likedByMe.value).toBe(false)
  })

  it('请求中阻止重复点击，换文章后忽略迟到的响应', async () => {
    const post = shallowRef({ id: 1, like_count: 10 })
    const state = usePostLikes(post)
    request.mockResolvedValueOnce({ liked: true, likes_count: 11 })
    const pending = state.handleLikePost()
    const duplicate = state.handleLikePost()
    post.value = { id: 2, like_count: 2 }
    await Promise.all([pending, duplicate])
    expect(request).toHaveBeenCalledOnce()
    expect(state.likeCount.value).toBe(2)
    expect(state.likedByMe.value).toBe(false)
  })
})
