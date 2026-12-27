/**
 * 首页分栏 SSR 渲染、侧栏卡片顺序与置顶区块自适应契约。
 *
 * 钉住三条观感契约：
 *   1. 公告与最新动态在站点数据之前，左右侧栏共用同一份卡片，关闭时不挂载侧栏。
 *   2. 置顶区块按"实际置顶条数"自适应：单篇走 feature 通栏特写（左大图 + 右标题摘要），
 *      ≥2 篇走网格且列数由条数封顶——posts_per_row 是上限而非固定值，2 篇摊 3 列会缺角；
 *      加载骨架/空态（条数 0）仍按设置出列，避免占位跳列。
 *   3. PostCard 的 feature 变体三件事不得回退：变体登记进类型联合、封面取 DETAIL 尺寸
 *      （通栏宽度下 CARD 尺寸的回落图会糊）、特写卡仍保留置顶徽标。
 */

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { renderToString } from '@vue/test-utils'
import HomeColumns from '~/components/HomeColumns.vue'

const ROOT = resolve(__dirname, '..', '..')
const homepageSource = readFileSync(resolve(ROOT, 'pages/index.vue'), 'utf-8')
const postCardSource = readFileSync(resolve(ROOT, 'components/PostCard.vue'), 'utf-8')

/** 取某个分支起始标记之后的源码窗口 */
function windowAfter(needle: string, span: number, source = homepageSource): string {
  const at = source.indexOf(needle)
  expect(at, `源码应包含 ${needle}`).toBeGreaterThan(-1)
  return source.slice(at, at + span)
}

describe('首页侧栏', () => {
  it('主题开关和位置传给分栏布局，唯一的侧栏按公告、动态、站点数据排序', () => {
    expect(homepageSource).toContain('<HomeColumns :sidebar="showSidebar && sidebarPosition">')
    const sidebar = homepageSource.split('<template #sidebar>')[1]?.split('<template #default>')[0]
    expect(homepageSource.match(/<template #sidebar>/g)).toHaveLength(1)
    expect(homepageSource.match(/<AnnouncementSidebarCard \/>/g)).toHaveLength(1)
    expect(homepageSource.match(/<ActivitySidebarCard \/>/g)).toHaveLength(1)
    expect(sidebar).toMatch(/<AnnouncementSidebarCard \/>[\s\S]*<ActivitySidebarCard \/>[\s\S]*t\('home\.siteStats'\)/)
  })

  it.each([
    { sidebar: 'left', order: ['sidebar', 'posts'], classes: ['order-2', 'lg:order-1'] },
    { sidebar: 'right', order: ['posts', 'sidebar'], classes: ['order-3'] },
    { sidebar: false, order: ['posts'], classes: [] }
  ] as const)('SSR 按 $sidebar 输出链接顺序与响应式布局', async ({ sidebar, order, classes }) => {
    const root = document.createElement('div')
    root.innerHTML = await renderToString(HomeColumns, {
      props: { sidebar },
      slots: {
        sidebar: '<a href="/activity">sidebar</a>',
        default: '<a href="/posts">posts</a>'
      }
    })
    expect([...root.querySelectorAll('a')].map(a => a.textContent)).toEqual(order)
    expect(root.firstElementChild?.classList.contains('lg:grid-cols-3')).toBe(Boolean(sidebar))
    const main = root.querySelector('a[href="/posts"]')?.parentElement
    expect(Array.from(main?.classList ?? [])).toEqual(expect.arrayContaining([
      'order-1', 'lg:order-2', sidebar ? 'lg:col-span-2' : 'lg:col-span-3'
    ]))
    if (sidebar) {
      const side = root.querySelector('a[href="/activity"]')?.parentElement
      expect(Array.from(side?.classList ?? [])).toEqual(expect.arrayContaining([...classes]))
    }
  })
})

describe('首页置顶区块列数自适应', () => {
  const gridSource = windowAfter('const pinnedGridClass', 900)

  it('列数取 posts_per_row 与实际条数的较小值', () => {
    expect(gridSource).toContain('pinnedPosts.value.length')
    expect(gridSource).toContain('Math.min(ft.postsPerRow.value, n)')
  })

  it('条数为 0（骨架/空态）时仍按设置出列，占位不跳列', () => {
    expect(gridSource).toContain('n === 0 ? ft.postsPerRow.value')
  })

  it('单篇置顶走 feature 通栏特写，而不是窄卡撑大间距', () => {
    expect(homepageSource).toContain('pinnedPosts.value.length === 1')
    expect(homepageSource).toMatch(/v-else-if="singlePinnedPost"[\s\S]{0,120}variant="feature"/)
    expect(homepageSource).not.toContain('pinnedSingleClass')
  })

  it('骨架分支不受条数封顶影响', () => {
    const skeleton = windowAfter('v-else-if="postsPending && pinnedPosts.length === 0"', 240)
    expect(skeleton).toContain('pinnedGridClass')
  })
})

describe('PostCard feature 通栏特写变体', () => {
  it('变体既在类型联合里，也有模板分支', () => {
    expect(postCardSource).toMatch(/type PostCardVariant = 'default' \| 'compact' \| 'feature'/)
    expect(postCardSource).toMatch(/v-else-if="variant === 'feature'"/)
  })

  it('特写卡取 DETAIL 尺寸封面，其余变体仍是 CARD 尺寸', () => {
    expect(postCardSource).toMatch(/props\.variant === 'feature' \? POST_COVER_DETAIL : POST_COVER_CARD/)
  })

  it('特写分支保留置顶徽标与两栏栅格（通栏不是纯图文块）', () => {
    // 用 v-else-if 的起始片段定位分支窗口，避开串里嵌套引号导致的转义噪声
    const branch = windowAfter('v-else-if="variant', 2600, postCardSource)
    expect(branch).toContain('isPinned')
    expect(branch).toContain('md:grid-cols-')
  })
})
