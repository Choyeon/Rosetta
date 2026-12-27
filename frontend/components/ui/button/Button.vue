<script setup lang="ts">
/**
 * 极简 SSR 安全 Button：
 *  - 不使用 reka-ui/Primitive（规避其 SSR span/button mismatch）
 *  - 不做模板分支；只用 <component :is> + v-if 两个分支
 *  - 完全无副作用地处理 asChild（简单透传 slot）
 */
import type { HTMLAttributes } from 'vue'
import type { ButtonVariants } from '.'
import { cn } from '~~/lib/utils'
import { buttonVariants } from '.'

interface Props {
  as?: string
  asChild?: boolean
  variant?: ButtonVariants['variant']
  size?: ButtonVariants['size']
  class?: HTMLAttributes['class']
  className?: HTMLAttributes['class']
  disabled?: boolean
  type?: 'button' | 'submit' | 'reset'
}

const props = withDefaults(defineProps<Props>(), {
  as: 'button',
  asChild: false,
  type: 'button'
})

// class 由 cn 合并一次。其余属性只透传给普通按钮，asChild 保持原插槽。
defineOptions({ inheritAttrs: false })
</script>

<template>
  <!-- asChild=true：简单透传 slot，不做任何 VNode 改写，无副作用 -->
  <slot v-if="asChild" />
  <component
    :is="as"
    v-else
    :type="as === 'button' ? type : undefined"
    :disabled="disabled"
    :class="cn(buttonVariants({ variant, size }), props.className, props.class)"
    v-bind="$attrs"
  >
    <slot />
  </component>
</template>
