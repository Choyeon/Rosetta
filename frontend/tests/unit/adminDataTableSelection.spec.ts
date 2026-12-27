/** 行、全选与批量工具栏由父组件持有同一份选择。 */
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import AdminDataTable from '~/components/admin/AdminDataTable.vue'

const rows = [{ id: '2' }, { id: 2 }]

describe('后台表格选择', () => {
  it('保留字符串键和数字键的区别，翻页清空选择后同步更新', async () => {
    const wrapper = mount(AdminDataTable<(typeof rows)[number]>, {
      props: {
        columns: [{ key: 'id', title: '编号' }],
        data: rows,
        rowKey: 'id',
        selectable: true,
        selectedIds: [2]
      },
      global: {
        stubs: {
          Table: { template: '<table><slot /></table>' },
          TableHeader: { template: '<thead><slot /></thead>' },
          TableBody: { template: '<tbody><slot /></tbody>' },
          TableHead: { template: '<th><slot /></th>' },
          TableRow: { template: '<tr><slot /></tr>' },
          TableCell: { template: '<td><slot /></td>' },
          Checkbox: {
            props: ['modelValue'],
            emits: ['update:modelValue'],
            template: '<button :aria-checked="modelValue" @click="$emit(\'update:modelValue\', !modelValue)" />'
          }
        }
      }
    })
    const states = () => wrapper.findAll('button').map(button => button.attributes('aria-checked'))
    expect(states()).toEqual(['false', 'false', 'true'])
    await wrapper.get('tbody button').trigger('click')
    expect(wrapper.emitted('update:selectedIds')).toEqual([[[2, '2']]])
    expect(wrapper.emitted('row-click')).toBeUndefined()
    // 事件送出前后都以父级回传的 prop 为准。
    expect(states()).toEqual(['false', 'false', 'true'])
    await wrapper.setProps({ selectedIds: [2, '2'] })
    expect(states()).toEqual(['true', 'true', 'true'])
    await wrapper.get('thead button').trigger('click')
    expect(wrapper.emitted('update:selectedIds')?.at(-1)).toEqual([[]])
    await wrapper.setProps({ selectedIds: [], data: [{ id: 3 }] })
    expect(states()).toEqual(['false', 'false'])
  })
})
