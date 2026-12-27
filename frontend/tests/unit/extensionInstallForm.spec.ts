/** 验证主题和插件安装弹窗各自保留表单和市场加载状态。 */
import { describe, expect, it, vi } from 'vitest'
import { useExtensionInstallForm } from '~~/composables/useExtensionInstallForm'

describe('扩展安装表单', () => {
  it('切换来源保留草稿，重新打开只重置当前弹窗', () => {
    const plugins = useExtensionInstallForm(vi.fn())
    const themes = useExtensionInstallForm(vi.fn())
    plugins.openInstall()
    plugins.installLocalSlug.value = 'hello-rosetta'
    themes.openInstall()
    themes.installLocalSlug.value = 'editorial-wp-style'
    themes.onInstallSourceChange('remote')
    themes.installRemoteUrl.value = 'https://example.org/theme.zip'
    themes.installRemoteChecksum.value = 'checksum'
    themes.installError.value = '失败'
    themes.onInstallSourceChange('upload')
    expect(themes.installError.value).toBe('')
    expect(themes.installLocalSlug.value).toBe('editorial-wp-style')
    expect(themes.installRemoteUrl.value).toBe('https://example.org/theme.zip')

    const file = new File(['fixture'], 'theme.zip')
    const input = document.createElement('input')
    input.type = 'file'
    input.addEventListener('change', themes.onInstallFileChange)
    const transfer = new DataTransfer()
    transfer.items.add(file)
    input.files = transfer.files
    themes.installError.value = '请选择文件'
    input.dispatchEvent(new Event('change'))
    expect(themes.installError.value).toBe('')
    expect(themes.installFile.value).toBe(file)
    themes.installOpen.value = false
    themes.openInstall()
    expect(themes.installOpen.value).toBe(true)
    expect(themes.installSource.value).toBe('local')
    expect(themes.installLocalSlug.value).toBe('')
    expect(themes.installRemoteUrl.value).toBe('')
    expect(themes.installRemoteChecksum.value).toBe('')
    expect(themes.installFile.value).toBeNull()
    expect(plugins.installLocalSlug.value).toBe('hello-rosetta')
  })

  it('只在选择市场时加载，失败允许重试，已加载的市场在重开后仍有效', () => {
    const load = vi.fn()
    const form = useExtensionInstallForm(load)
    form.openInstall()
    form.onInstallSourceChange('unknown')
    expect(form.installSource.value).toBe('local')
    expect(load).not.toHaveBeenCalled()
    form.onInstallSourceChange('market')
    expect(load).toHaveBeenCalledOnce()
    form.onInstallSourceChange('remote')
    form.onInstallSourceChange('market')
    expect(load).toHaveBeenCalledTimes(2)
    form.marketLoaded.value = true
    form.openInstall()
    form.onInstallSourceChange('market')
    expect(load).toHaveBeenCalledTimes(2)
  })
})
