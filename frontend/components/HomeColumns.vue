<!-- 首页最新文章和侧栏。左右分别放置插槽，保持桌面阅读和键盘顺序，窄屏始终先显示文章。 -->
<script setup lang="ts">
import type { ThemeModsRuntime } from '~~/composables/useFrontendTheme'

defineProps<{ sidebar: ThemeModsRuntime['sidebar_position'] | false }>()
</script>

<template>
  <div
    class="grid grid-cols-1 gap-10"
    :class="{ 'lg:grid-cols-3': sidebar }"
  >
    <div
      v-if="sidebar === 'left'"
      class="flex flex-col gap-6 order-2 lg:order-1"
    >
      <slot name="sidebar" />
    </div>
    <div
      class="order-1 lg:order-2"
      :class="sidebar ? 'lg:col-span-2' : 'lg:col-span-3'"
    >
      <slot />
    </div>
    <div
      v-if="sidebar === 'right'"
      class="flex flex-col gap-6 order-3"
    >
      <slot name="sidebar" />
    </div>
  </div>
</template>
