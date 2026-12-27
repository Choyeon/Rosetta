/**
 * 重新生成 lib/lucide-svg-icons-all.ts（v2 —— 真实 iconNode 数据版）：
 *
 * SSR 端 @lucide/vue（vite resolveId 指向本文件）渲染结果必须与客户端
 * 真实 @lucide/vue 字节级一致，否则每个图标都是 hydration mismatch：
 *   - v1 的 rect placeholder 导致 svg 子节点 rect vs path 节点级 mismatch；
 *   - 手写 lucide-svg-icons.ts 的 path/class 与真实包不一致（class 缺
 *     `lucide lucide-x-icon lucide-x` 前缀、width/height 缺失、个别 d 数据偏差）。
 *
 * v2 直接从 node_modules/@lucide/vue 的 esm icons 提取真实 __iconNode，
 * 复刻 createLucideIcon 的确定渲染（无 Context provider 时全部走默认值）。
 *
 * 新增图标后运行 node scripts/gen-lucide-ssr-shim.mjs。
 * --check 只对账，不写入文件。
 */
import { readFileSync, writeFileSync, readdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const __dirname = dirname(fileURLToPath(import.meta.url))
const root = resolve(__dirname, '..')
const pkgDir = resolve(root, 'node_modules/@lucide/vue')
const iconsDir = resolve(pkgDir, 'dist/esm/icons')
const dts = readFileSync(resolve(pkgDir, 'dist/lucide-vue.d.ts'), 'utf-8')

// 只为业务使用的具名导入生成 SVG，包含本地改名和 re-export。
// 不扫 node_modules、构建产物或测试。用语法树区分真实导入、注释和类型。
const sourceDirs = new Set([
  'components', 'composables', 'layouts', 'lib', 'middleware', 'pages',
  'plugins', 'stores', 'utils', 'config', 'server'
])
const requested = new Set()
function collectImports(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const file = resolve(dir, entry.name)
    if (entry.isDirectory()) {
      if (dir !== root || sourceDirs.has(entry.name)) collectImports(file)
      continue
    }
    if (!/\.(?:vue|[jt]sx?)$/.test(file) || entry.name === 'lucide-svg-icons-all.ts') continue
    let src = readFileSync(file, 'utf8')
    if (!src.includes('@lucide/vue')) continue
    if (file.endsWith('.vue')) {
      src = [...src.matchAll(/<script\b[^>]*>([\s\S]*?)<\/script>/gi)].map(m => m[1]).join('\n')
    }
    for (const node of ts.createSourceFile(file, src, ts.ScriptTarget.Latest).statements) {
      if (!ts.isImportDeclaration(node) && !ts.isExportDeclaration(node)) continue
      if (node.moduleSpecifier?.text !== '@lucide/vue') continue
      const clause = ts.isImportDeclaration(node) ? node.importClause : node
      if (!clause || clause.isTypeOnly) continue
      const bindings = ts.isImportDeclaration(node) ? clause.namedBindings : clause.exportClause
      if (clause.name || !bindings?.elements) throw new Error(`Use named @lucide/vue imports in ${file}`)
      for (const item of bindings.elements) {
        if (!item.isTypeOnly) requested.add((item.propertyName ?? item.name).text)
      }
    }
  }
}
collectImports(root)

// ---- 1. 解析 declared 名（canonical）与 kebab（来自 lucide.dev/icons/<kebab> URL）----
// @component @name AArrowDown ... @see .../icons/a-arrow-down ... declare const AArrowDown: LucideIcon;
const declared = new Map() // canonicalName -> kebab
for (const m of dts.matchAll(/@name ([A-Za-z0-9_]+)[\s\S]{0,2000}?icons\/([a-z0-9-]+)[\s\S]{0,2000}?declare const ([A-Za-z0-9_]+): LucideIcon;/g)) {
  if (m[1] !== m[3]) continue // @name 与 declare 名必须一致，防止跨块误匹配
  declared.set(m[3], m[2])
}

// ---- 2. 解析导出语句（可能跨多行）：export { A, B as C, ... } -> exportedName -> canonicalName ----
const exportMatch = dts.match(/^export \{[\s\S]*?\}/m)
const aliasOf = new Map() // exportedName -> canonicalName
for (const part of (exportMatch?.[0] ?? '').replace(/^export \{|\}$/g, '').split(',')) {
  const seg = part.trim()
  if (!seg) continue
  const asMatch = seg.match(/^([\w]+) as ([\w]+)$/)
  if (asMatch) aliasOf.set(asMatch[2], asMatch[1])
  else aliasOf.set(seg, seg)
}

// ---- 3. 提取每个 canonical 的 __iconNode ----
function extractIconNode(kebab) {
  const file = resolve(iconsDir, `${kebab}.mjs`)
  const src = readFileSync(file, 'utf-8')
  const m = src.match(/const __iconNode = (\[[\s\S]*?\]);\s*\n/)
  if (!m) throw new Error(`no __iconNode in ${file}`)
  // 字面量含未加引号的键（d: / key:）——是合法 JS，直接 eval
  return new Function(`return ${m[1]}`)()
}

// ---- 4. 生成 ----
const canonicalEmitted = new Set()
const lines = []
const aliasLines = []

// 排序：canonical 优先 emit，别名 re-export
for (const exportedName of [...requested].sort()) {
  const canonicalName = aliasOf.get(exportedName)
  const kebab = declared.get(canonicalName)
  if (!kebab) throw new Error(`Unknown Lucide icon: ${exportedName}`)
  if (!canonicalEmitted.has(canonicalName)) {
    const iconNode = extractIconNode(kebab)
    canonicalEmitted.add(canonicalName)
    lines.push(`export const ${canonicalName} = /* @__PURE__ */ ssrIcon('${kebab}', ${JSON.stringify(iconNode)})`)
  }
  if (exportedName !== canonicalName) {
    aliasLines.push(`export { ${canonicalName} as ${exportedName} }`)
  }
}

const header = `/**
 * SSR-only shim that Vite resolver substitutes for \`@lucide/vue\` when
 * building/rendering on the server (see \`rosetta-lucide-ssr-fix\` in nuxt.config.ts).
 *
 * 本文件由 scripts/gen-lucide-ssr-shim.mjs 生成（勿手改）。
 *
 * v2（2026-10-01）：从 @lucide/vue dist esm icons 提取**真实 __iconNode**，
 * 服务端渲染与客户端真实包字节级一致（class 前缀 / width/height / path 数据
 * 全部对齐）——v1 的 rect placeholder 与手写 path 都会导致 hydration mismatch。
 *
 * 渲染语义复刻 createLucideIcon/Icon.mjs 的确定性路径（无 Provider 上下文）：
 *   svg 属性 = defaultAttributes，class = \`lucide lucide-<kebab>-icon lucide-<kebab>\`，
 *   其余 attrs（class/style 等）经 inheritAttrs fallthrough 合并，与客户端一致。
 *
 * Client builds use the original npm: @lucide/vue package (paths correct).
 */
import { defineComponent, h } from 'vue'
import type { DefineComponent } from 'vue'

type IconNode = ReadonlyArray<readonly [string, Record<string, unknown>]>

const defaultAttrs: Record<string, string | number> = {
  'xmlns': 'http://www.w3.org/2000/svg',
  'width': 24,
  'height': 24,
  'viewBox': '0 0 24 24',
  'fill': 'none',
  'stroke': 'currentColor',
  'stroke-width': 2,
  'stroke-linecap': 'round',
  'stroke-linejoin': 'round'
}

const toPascal = (s: string): string =>
  s.split('-').map((p) => (p ? p.charAt(0).toUpperCase() + p.slice(1) : '')).join('')
const toKebab = (s: string): string => s.replace(/([a-z0-9])([A-Z])/g, '$1-$2').toLowerCase()
// ⚠️ 与 npm Icon.mjs 逐字节对齐：第一段 class 走 kebab(pascal(name)) 往返，
// 名字含数字时连字符会在 Pascal 化时被合并（link-2 -> Link2 -> link2），
// 这是 @lucide/vue v1.37 客户端的实际行为（含 bug 语义），SSR shim 必须复刻，
// 否则出现 Hydration class mismatch（/friends 页 lucide-link-2 实证 2026-10-01）。
const iconClass = (name: string): string =>
  \`lucide lucide-\${toKebab(toPascal(name))}-icon lucide-\${toKebab(name)}\`

const ssrIcon = (name: string, iconNode: IconNode): DefineComponent =>
  defineComponent({
    name: \`LucideSSR_\${name}\`,
    inheritAttrs: true,
    setup() {
      return () =>
        h(
          'svg',
          { ...defaultAttrs, class: iconClass(name) },
          iconNode.map(([tag, props]) => h(tag, props))
        )
    }
  }) as unknown as DefineComponent

// ==== Project icons（${lines.length} canonical icons）====
`

const target = resolve(root, 'lib/lucide-svg-icons-all.ts')
const output = header + [...lines, ...aliasLines].join('\n') + '\n'
if (process.argv.includes('--check')) {
  if (readFileSync(target, 'utf8').replaceAll('\r\n', '\n') !== output)
    throw new Error('SSR 图标与当前引用不符，请在 frontend 下运行 node scripts/gen-lucide-ssr-shim.mjs')
} else {
  writeFileSync(target, output)
}
console.log(`SSR icons: canonical=${lines.length} aliases=${aliasLines.length}`)
