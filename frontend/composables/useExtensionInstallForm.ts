/** 主题和插件安装弹窗各自拥有表单状态，市场索引在首次成功加载后可跨次打开复用。 */
import { ref, shallowRef } from 'vue'

export function useExtensionInstallForm(loadMarket: () => Promise<void>) {
  const marketLoaded = ref(false)
  const installOpen = ref(false)
  const installSource = ref<'local' | 'remote' | 'upload' | 'market'>('local')
  const installBusy = ref(false)
  const installLocalSlug = ref('')
  const installRemoteUrl = ref('')
  const installRemoteChecksum = ref('')
  const installFile = shallowRef<File | null>(null)
  const installError = ref('')

  function openInstall() {
    installSource.value = 'local'
    installLocalSlug.value = ''
    installRemoteUrl.value = ''
    installRemoteChecksum.value = ''
    installFile.value = null
    installError.value = ''
    installOpen.value = true
  }

  function onInstallSourceChange(v: unknown) {
    const s = String(v ?? 'local')
    installSource.value = s === 'remote' || s === 'upload' || s === 'market' ? s : 'local'
    installError.value = ''
    if (installSource.value === 'market' && !marketLoaded.value) void loadMarket()
  }

  function onInstallFileChange(e: Event) {
    const input = e.target as HTMLInputElement
    installFile.value = input.files?.[0] ?? null
    installError.value = ''
  }

  return {
    installOpen, installSource, installBusy, installError, installLocalSlug,
    installRemoteUrl, installRemoteChecksum, installFile, marketLoaded,
    openInstall, onInstallSourceChange, onInstallFileChange
  }
}
