/** 长评论列表会反复渲染操作按钮。检查 SSR 体积、样式覆盖与交互透传。 */
import { mount, renderToString } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import { Button } from '~/components/ui/button'

describe('共用按钮', () => {
  it('服务端只输出一次合并的样式，调用方可覆盖默认大小', async () => {
    const html = await renderToString(Button, {
      props: { variant: 'ghost', size: 'sm', className: 'gap-1' },
      attrs: { class: 'h-7 px-2' }
    })
    const classes = html.match(/class="([^"]+)"/)?.[1]?.split(' ') ?? []
    expect(classes).toEqual(expect.arrayContaining(['h-7', 'px-2', 'gap-1']))
    expect(classes).not.toContain('h-9')
    expect(classes).not.toContain('px-3')
    expect(new Set(classes).size).toBe(classes.length)
    expect(classes.join(' ').length).toBeLessThan(120)
  })

  it('属性和点击事件只透传一次，禁用时不能点击', async () => {
    const onClick = vi.fn()
    const wrapper = mount(Button, { attrs: { 'aria-label': '举报', onClick } })
    const button = wrapper.get('button')
    expect(button.attributes('aria-label')).toBe('举报')
    expect(button.attributes('type')).toBe('button')
    await button.trigger('click')
    await wrapper.setProps({ disabled: true })
    await button.trigger('click')
    expect(onClick).toHaveBeenCalledOnce()
  })

  it('链接与透传插槽不会额外嵌套按钮', async () => {
    const link = mount(Button, { props: { as: 'a' }, attrs: { href: '/posts' } })
    expect(link.get('a').attributes('href')).toBe('/posts')
    expect(link.get('a').attributes('type')).toBeUndefined()
    const child = mount(Button, { props: { asChild: true }, slots: { default: '<a>阅读</a>' } })
    expect(child.find('button').exists()).toBe(false)
    expect(child.get('a').text()).toBe('阅读')
  })
})
