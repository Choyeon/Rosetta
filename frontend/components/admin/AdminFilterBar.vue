<!--
  管理列表通用筛选条（关键字/状态/日期范围），组件只负责输入形态与 emit search/reset，不发请求。
  硬契约：筛选值与分页在调用方耦合——@search / @reset 都必须把页码重置为 1 再重查，
  否则会出现"第 5 页 + 新条件"的空结果假象；日期统一 YYYY-MM-DD 字符串，
  对应后端查询参数 created_start / created_end（互锁细则见 script 内注释）。
-->
<script setup lang="ts" generic="TStatus extends string = string">
/* 通用管理列表筛选条：关键字 + 状态 + 日期范围（开始/结束互锁） + 筛选/重置按钮
 *
 * 使用示例：
 *   <AdminFilterBar
 *     v-model:keyword="keyword"
 *     v-model:status="status"
 *     v-model:created-start="startDate"
 *     v-model:created-end="endDate"
 *     :status-options="[{ value: 'all', label: '全部' }, { value: 'pending', label: '待审' }]"
 *     search-placeholder="搜索评论内容或作者..."
 *     @search="reload(1)"
 *     @reset="resetAll"
 *   >
 *     <template #extraFilters>
 *       <Select v-model="authorFilter">…</Select>
 *     </template>
 *   </AdminFilterBar>
 *
 * 日期互锁规则（用户要求：选了 5 号之后，之前的日期在结束日期就无法选中）：
 *   - 结束日期 min = 已选的开始日期（避免 end < start）
 *   - 开始日期 max = 已选的结束日期（避免 start > end）
 *   - 两者的最大可选日期都 ≤ 今天（防止未来时间瞎选）
 *   - start 更新后若 end < start → 自动把 end 拉到 start 的值
 *   - 选完 start 后自动把焦点交给 end（如果 end 还没填）
 *   - 日期值统一格式 YYYY-MM-DD（字符串），传给后端 created_start / created_end
 */
import { Search, X, Calendar, RotateCcw } from '@lucide/vue'
import { toYMD } from '~~/lib/datetime'
import { Input } from '~~/components/ui/input'
import { Button } from '~~/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from '~~/components/ui/select'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger
} from '~~/components/ui/tooltip'

interface StatusOption {
  value: TStatus | 'all'
  label: string
}

const props = withDefaults(defineProps<{
  keyword?: string
  status?: TStatus | 'all'
  statusOptions?: StatusOption[]
  createdStart?: string | null
  createdEnd?: string | null
  searchPlaceholder?: string
  showStatus?: boolean
  showDateRange?: boolean
  loading?: boolean
}>(), {
  keyword: '',
  statusOptions: () => [],
  createdStart: null,
  createdEnd: null,
  searchPlaceholder: '搜索...',
  showStatus: true,
  showDateRange: true,
  loading: false
})

const emit = defineEmits<{
  (e: 'update:keyword', v: string): void
  (e: 'update:status', v: TStatus | 'all'): void
  (e: 'update:createdStart' | 'update:createdEnd', v: string | null): void
  (e: 'search' | 'reset'): void
}>()

// ---- 本地值（允许 enter 键即时触发 search emit，无状态抖动）----
const localKeyword = defineModel<string>('keyword', { default: '' })
const localStatus = defineModel<TStatus | 'all'>('status', { default: 'all' })
const localStart = defineModel<string | null>('createdStart', { default: null })
const localEnd = defineModel<string | null>('createdEnd', { default: null })

const endInputRef = ref<HTMLInputElement | null>(null)

const todayStr = computed(() => toYMD())

// ---- 属性（给 <input type="date"> 的 min/max，实现日期互锁）----
// 注意：`min`/`max` 的类型是 `Numberish | undefined`，**不接受 null**。
// 这里统一把"没有下界"表达成 undefined（属性直接不渲染），
// 而不是把 null 绑上去——后者在 vue-tsc 下是 TS2322，`pnpm typecheck` 直接红。
const startMax = computed(() => localEnd.value || todayStr.value)
const endMin = computed(() => localStart.value || undefined)
const endMax = todayStr

watch(localStart, (val) => {
  if (!val) return
  // 开始日期大于结束日期 → 自动把结束日期拉齐（不允许 end < start）
  if (localEnd.value && val > localEnd.value) {
    localEnd.value = val
  }
  // 选完开始后，如果结束还没填，自动 focus 结束输入框
  nextTick(() => {
    if (!localEnd.value && endInputRef.value) {
      endInputRef.value.showPicker?.()
      endInputRef.value.focus()
    }
  })
})

function updateKeyword(value: string | number) {
  localKeyword.value = String(value)
}

function updateStatus(value: string | undefined) {
  localStatus.value = props.statusOptions.find(option => String(option.value) === value)?.value ?? 'all'
}

function updateDate(event: Event, target: 'start' | 'end') {
  const value = (event.target as HTMLInputElement).value
  if (target === 'start') {
    localStart.value = value || null
  } else {
    if (value && localStart.value && value < localStart.value) {
      // 显式拦截：用户手动选的结束时间早于开始 → 自动拉平到开始
      localEnd.value = localStart.value
    } else {
      localEnd.value = value || null
    }
  }
}

function clearStart() {
  localStart.value = null
}
function clearEnd() {
  localEnd.value = null
}

function doSearch() {
  emit('search')
}

function doReset() {
  localKeyword.value = ''
  localStatus.value = 'all'
  localStart.value = null
  localEnd.value = null
  emit('reset')
}
</script>

<template>
  <div class="card-surface no-glow flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between p-3 md:p-4 rounded-[14px] border border-border/60 bg-card/60 backdrop-blur-sm shadow-[0_1px_2px_rgba(0,0,0,0.03)]">
    <!-- 左：关键字 + 状态 + 日期范围
         窄屏（<sm）用两列栅格而不是竖排堆叠：状态/分类这类 140px 窄控件并排一行，
         日期范围整行（两个 date input + 箭头压不进半列）。order-last 只是将日期条挪到
         本组末尾，避免它把状态与 #extraFilters 之间劈出一个空洞。 -->
    <div class="grid grid-cols-2 gap-3 flex-1 sm:flex sm:flex-row sm:flex-wrap sm:items-center min-w-0">
      <div class="relative col-span-2 sm:min-w-[240px] sm:flex-1 max-w-md">
        <Search class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
        <Input
          :model-value="localKeyword"
          class="pl-9 h-9 rounded-[10px]"
          :placeholder="searchPlaceholder"
          @update:model-value="updateKeyword"
          @keyup.enter="doSearch"
        />
      </div>

      <Select
        v-if="showStatus && statusOptions.length > 0"
        :model-value="String(localStatus)"
        @update:model-value="updateStatus"
      >
        <SelectTrigger class="w-full h-9 rounded-[10px] sm:w-[140px]">
          <SelectValue placeholder="状态" />
        </SelectTrigger>
        <SelectContent>
          <SelectItem
            v-for="opt in statusOptions"
            :key="String(opt.value)"
            :value="String(opt.value)"
          >
            {{ opt.label }}
          </SelectItem>
        </SelectContent>
      </Select>

      <div
        v-if="showDateRange"
        class="order-last col-span-2 flex min-w-0 max-w-full flex-col sm:flex-row gap-2 sm:items-center rounded-[12px] border border-border/60 bg-background/60 px-3 py-2 sm:order-none"
      >
        <Tooltip>
          <TooltipTrigger as-child>
            <div class="flex items-center gap-1.5 shrink-0">
              <Calendar class="size-4 text-primary" />
              <span class="text-xs font-medium text-muted-foreground">日期</span>
            </div>
          </TooltipTrigger>
          <TooltipContent>
            <p class="text-xs">
              结束日期不能早于开始日期；选择开始后会自动弹出结束日期
            </p>
          </TooltipContent>
        </Tooltip>

        <div class="flex min-w-0 flex-col gap-1.5 min-[480px]:flex-row min-[480px]:items-center">
          <div class="flex min-w-0 flex-1 items-center gap-1">
            <span class="shrink-0 text-sm text-muted-foreground min-[480px]:hidden">开始</span>
            <input
              type="date"
              class="h-10 w-full min-w-0 flex-1 rounded-md border border-input bg-background px-2 text-base text-foreground sm:h-8 sm:w-36 sm:border-transparent sm:bg-transparent sm:text-sm transition-colors hover:border-border focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-0 focus:bg-background disabled:cursor-not-allowed disabled:opacity-50"
              :value="localStart ?? ''"
              :max="startMax"
              aria-label="开始日期"
              placeholder="开始"
              @change="updateDate($event, 'start')"
            >
            <button
              v-if="localStart"
              type="button"
              class="inline-flex size-9 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-muted hover:text-foreground sm:size-7"
              title="清除开始日期"
              @click="clearStart"
            >
              <X class="size-3.5" />
            </button>
          </div>

          <span
            class="hidden shrink-0 select-none px-0.5 text-xs text-muted-foreground min-[480px]:inline"
            aria-hidden="true"
          >→</span>

          <div class="flex min-w-0 flex-1 items-center gap-1">
            <span class="shrink-0 text-sm text-muted-foreground min-[480px]:hidden">结束</span>
            <input
              ref="endInputRef"
              type="date"
              class="h-10 w-full min-w-0 flex-1 rounded-md border border-input bg-background px-2 text-base text-foreground sm:h-8 sm:w-36 sm:border-transparent sm:bg-transparent sm:text-sm transition-colors hover:border-border focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-0 focus:bg-background disabled:cursor-not-allowed disabled:opacity-50"
              :value="localEnd ?? ''"
              :min="endMin"
              :max="endMax"
              aria-label="结束日期"
              placeholder="结束"
              @change="updateDate($event, 'end')"
            >
            <button
              v-if="localEnd"
              type="button"
              class="inline-flex size-9 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-muted hover:text-foreground sm:size-7"
              title="清除结束日期"
              @click="clearEnd"
            >
              <X class="size-3.5" />
            </button>
          </div>
        </div>
      </div>

      <slot name="extraFilters" />
    </div>

    <!-- 右：搜索/重置按钮 -->
    <div class="flex items-center gap-2 justify-end">
      <Button
        variant="outline"
        size="sm"
        class="h-9 rounded-[10px]"
        :disabled="loading"
        @click="doReset"
      >
        <RotateCcw
          data-icon="inline-start"
          class="mr-1.5"
        />
        重置
      </Button>
      <Button
        size="sm"
        class="h-9 rounded-[10px]"
        :disabled="loading"
        @click="doSearch"
      >
        <Search
          data-icon="inline-start"
          class="mr-1.5"
        />
        {{ loading ? '加载中...' : '搜索' }}
      </Button>
    </div>
  </div>
</template>
