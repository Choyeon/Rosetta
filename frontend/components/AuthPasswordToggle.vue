<!-- 登录和注册共用的密码显隐按钮。每个输入框独立控制状态，键盘焦点留在按钮上。 -->
<script setup lang="ts">
import { Eye, EyeOff } from '@lucide/vue'

defineProps<{ minimal?: boolean }>()
const visible = defineModel<boolean>({ required: true })
const { t } = useI18n()
const label = computed(() => visible.value
  ? t('auth.hidePassword', '隐藏密码')
  : t('auth.showPassword', '显示密码'))
</script>

<template>
  <button
    type="button"
    class="absolute right-0 top-1/2 inline-flex size-11 -translate-y-1/2 items-center justify-center transition-colors focus-visible:outline-offset-[-3px]"
    :class="minimal
      ? 'text-muted-foreground hover:text-foreground'
      : 'rounded-md text-white/75 hover:text-white hover:bg-white/10 focus-visible:outline-white'"
    :aria-label="label"
    :title="label"
    @click="visible = !visible"
  >
    <component
      :is="visible ? EyeOff : Eye"
      class="size-4"
      aria-hidden="true"
    />
  </button>
</template>
