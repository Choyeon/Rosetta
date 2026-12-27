<!--
  通用后台数据表格：列配置驱动 + cell-<key> 具名插槽 + 可选行选择/骨架屏/空态。
  硬契约：selectedIds 是受控 prop——选中态由父级持有并在翻页/重查时自行清空，
  组件内部不持久化；操作列仅在调用方提供 #actions 插槽时渲染；行选中靠
  data-state="selected" 属性呈现，对应装饰样式在 admin-ui.css 冻结层内。
-->
<script setup lang="ts" generic="T">
import { computed } from 'vue'
import { Skeleton } from '~~/components/ui/skeleton'
import { Checkbox } from '~~/components/ui/checkbox'
import { Inbox } from '@lucide/vue'
import { cn } from '~~/lib/utils'
import type { AdminColumn as Column } from '~~/types/admin'

interface Props {
  columns: Column[]
  data: T[]
  loading?: boolean
  rowKey: keyof T | ((row: T) => string | number)
  selectable?: boolean
  selectedIds?: Array<string | number>
  skeletonRows?: number
  headerClass?: string
  rowClass?: (row: T, index: number) => string | undefined
  /** 透传到 <table> 的类；列表列宽固定时传 `table-fixed`，否则 auto 布局会把长标题撑爆表格 */
  tableClass?: string
}

const props = withDefaults(defineProps<Props>(), {
  loading: false,
  selectable: false,
  selectedIds: () => [],
  skeletonRows: 5,
  headerClass: undefined,
  rowClass: undefined,
  tableClass: ''
})

const emit = defineEmits<{
  (e: 'update:selectedIds', value: Array<string | number>): void
  (e: 'row-click', row: T): void
}>()

function getKey(row: T): string | number {
  if (typeof props.rowKey === 'function') return props.rowKey(row)
  return row[props.rowKey] as unknown as string | number
}

// 行样式、复选框与全选共享同一份索引，不在每个单元格线性扫描已选列表。
const selectedKeys = computed(() => new Set(props.selectedIds))
function isSelected(row: T): boolean {
  return selectedKeys.value.has(getKey(row))
}

function toggleRow(row: T, checked: boolean) {
  const key = getKey(row)
  const next = new Set(selectedKeys.value)
  if (checked) next.add(key)
  else next.delete(key)
  emit('update:selectedIds', Array.from(next))
}

const allSelected = computed({
  get: () => props.data.length > 0 && props.data.every(isSelected),
  set: (checked: boolean) => {
    emit('update:selectedIds', checked ? props.data.map(getKey) : [])
  }
})

const alignClass: Record<string, string> = {
  left: 'text-left',
  right: 'text-right',
  center: 'text-center'
}
</script>

<template>
  <Table
    :class="tableClass"
    :aria-busy="loading"
  >
    <TableHeader>
      <TableRow :class="cn('hover:bg-transparent bg-muted/30', headerClass)">
        <TableHead
          v-if="selectable"
          scope="col"
          class="w-10"
        >
          <Checkbox
            v-model="allSelected"
            aria-label="全选"
          />
        </TableHead>
        <TableHead
          v-for="col in columns"
          :key="col.key"
          scope="col"
          :class="cn('text-xs font-semibold tracking-wide', col.align && alignClass[col.align], col.class)"
        >
          {{ col.title }}
        </TableHead>
        <TableHead
          v-if="$slots.actions"
          scope="col"
          class="w-36 text-right text-xs font-semibold tracking-wide"
        >
          操作
        </TableHead>
      </TableRow>
    </TableHeader>
    <TableBody>
      <!-- 骨架屏 -->
      <TableRow
        v-for="n in loading ? skeletonRows : 0"
        :key="`skeleton-${n}`"
        aria-hidden="true"
        class="hover:bg-transparent"
      >
        <TableCell v-if="selectable">
          <Skeleton class="size-4" />
        </TableCell>
        <TableCell
          v-for="col in columns"
          :key="col.key"
        >
          <Skeleton class="h-4 w-full max-w-[160px]" />
        </TableCell>
        <TableCell v-if="$slots.actions">
          <Skeleton class="ml-auto size-4" />
        </TableCell>
      </TableRow>

      <!-- 空态 -->
      <TableRow
        v-if="!loading && data.length === 0"
        class="hover:bg-transparent"
      >
        <TableCell
          :colspan="columns.length + (selectable ? 1 : 0) + ($slots.actions ? 1 : 0)"
          class="h-40 text-center"
        >
          <slot name="empty">
            <div
              role="status"
              class="flex flex-col items-center justify-center gap-3 text-muted-foreground"
            >
              <Inbox
                class="size-8"
                aria-hidden="true"
              />
              <span class="text-sm">暂无数据</span>
            </div>
          </slot>
        </TableCell>
      </TableRow>

      <!-- 数据行 -->
      <TableRow
        v-for="(row, i) in data"
        :key="getKey(row)"
        :data-state="isSelected(row) ? 'selected' : undefined"
        :class="rowClass && rowClass(row, i)"
        @click="emit('row-click', row)"
      >
        <TableCell v-if="selectable">
          <Checkbox
            :model-value="isSelected(row)"
            :aria-label="`选择 ${getKey(row)}`"
            @update:model-value="(c: boolean | 'indeterminate') => toggleRow(row, c === true)"
            @click.stop
          />
        </TableCell>
        <TableCell
          v-for="col in columns"
          :key="col.key"
          :class="cn(col.align && alignClass[col.align], col.class)"
        >
          <slot
            :name="`cell-${col.key}`"
            :row="row"
            :value="(row as Record<string, unknown>)[col.key]"
          >
            {{ (row as Record<string, unknown>)[col.key] }}
          </slot>
        </TableCell>
        <TableCell
          v-if="$slots.actions"
          class="text-right"
          @click.stop
        >
          <!-- 操作列自己负责间距：调用方过去各自写 gap-1 / 什么都不写，
               结果是同一张表里按钮有的贴在一起有的分开。 -->
          <div class="inline-flex items-center justify-end gap-1">
            <slot
              name="actions"
              :row="row"
            />
          </div>
        </TableCell>
      </TableRow>
    </TableBody>
  </Table>
</template>
