<!--
  文章卡片（default 网格版 / compact 横条版 / feature 通栏特写版三副骨架，由 variant 选择）。
  字段读取一律 snake_case + camelCase 双写兜底：后端不同接口混用两种命名，只留一种会静默丢值。
  title/excerpt/category.name 假定后端返回完整四语 dict（缺 key 即无兜底，见 §7.3）；
  封面只允许走 lib/post-cover 的 postCoverUrl —— 无封面回落 picsum seed 图（外链），
  seed 两端派生，改成随机器或本地时态会直接造成水合 mismatch；picsum 不可达时
  @error 切站内占位封面（handlePostCoverError）。feature 取 DETAIL 尺寸（通栏宽度下 CARD 尺寸会糊）。
  compact 变体 Tag 封顶 4 个属有意的排版契约。
  「预计阅读 N 分钟」走 PostReadingTime —— 分钟数只读后端 reading_time 持久化列，
  卡片与详情页共用同一个数，前端不再复算（列表口 defer(content)，正文不在载荷里）。
  浏览/评论/点赞三档同进同退：计数由列表口聚合进载荷（likes_count / comments_count），
  卡片只读不写——点赞是详情页的动作，卡片上没有按钮却显示旧计数会误导读者。
-->
<template>
  <article
    v-if="variant === 'compact'"
    class="card-surface lift-hover group min-w-0 overflow-hidden flex gap-0 text-card-foreground"
  >
    <NuxtLink
      v-if="coverImage"
      :to="postHref"
      class="block shrink-0 w-[88px] min-[375px]:w-[104px] sm:w-[168px] md:w-[180px] aspect-[4/3] sm:aspect-auto sm:h-auto sm:min-h-full overflow-hidden bg-muted"
    >
      <img
        :src="coverImage"
        :alt="postTitle"
        width="640"
        height="427"
        class="h-full w-full object-cover transition-transform duration-500 ease-out motion-safe:group-hover:scale-[1.035]"
        loading="lazy"
        decoding="async"
        fetchpriority="low"
        sizes="(max-width: 374px) 88px, (max-width: 640px) 104px, (max-width: 768px) 168px, 180px"
        @error="handlePostCoverError($event, post)"
      >
    </NuxtLink>

    <div class="flex-1 min-w-0 p-3.5 sm:p-5 flex flex-col">
      <!-- 徽章行：分类 + 置顶固定在左，标签横向滚动（掘金/知乎/Medium 移动端模式）。
           窄屏 141px 内容区里，4 枚标签若换行会把卡片撑成三行；改成单行横滑后，
           信息完整可见、卡片高度恒定、无溢出。 -->
      <div class="flex items-center gap-1.5 sm:gap-2 mb-1.5 sm:mb-2 min-w-0">
        <CategoryBadge
          v-if="categoryName"
          :color="categoryColor"
          :icon="post.category?.icon ?? null"
          :label="categoryName"
          :to="categoryLink"
          size="sm"
          class="shrink-0"
        />
        <Badge
          v-if="isPinned"
          variant="default"
          class="ap-pinned-badge text-[11px] h-5 px-2 shrink-0"
        >
          {{ t('posts.pinned') }}
        </Badge>
        <!-- 紧凑卡片：一行 Tag 上限 4 个（防止挤压正文） -->
        <div class="flex items-center gap-1.5 sm:gap-2 flex-nowrap overflow-x-auto no-scrollbar min-w-0">
          <TagBadge
            v-for="tag in compactTags"
            :key="tag.id"
            :color="tag.color"
            :icon="tag.icon"
            :label="tag.name"
            :to="localeHref(`/tags/${tag.slug}`)"
            size="sm"
            class="shrink-0"
          />
        </div>
      </div>

      <h2 class="font-display text-[0.95rem] sm:text-lg font-semibold leading-snug line-clamp-2 wrap-anywhere text-pretty group-hover:underline underline-offset-4 decoration-primary/50">
        <NuxtLink :to="postHref"><HighlightText
          :text="postTitle"
          :keyword="highlight"
        /></NuxtLink>
      </h2>

      <p class="line-clamp-2 text-muted-foreground leading-relaxed mt-1.5 sm:mt-2 text-[0.8125rem] sm:text-sm wrap-anywhere">
        <HighlightText
          :text="excerptText"
          :keyword="highlight"
        />
      </p>

      <!-- 元信息在窄屏拆成「作者行 / 日期与阅读行 / 数据行」三段堆叠：
           内容区只有 ~141px，旧的单行 flex-wrap 会把 7 个元素折成 4 行。
           ≥sm 恢复成「作者+日期+阅读 ←→ 浏览/评论/点赞」的左右两端对齐。 -->
      <div class="mt-auto pt-2.5 sm:pt-3 flex flex-col gap-1.5 text-xs text-muted-foreground sm:flex-row sm:flex-wrap sm:items-center sm:justify-between sm:gap-x-3 sm:gap-y-1">
        <div class="flex flex-col gap-1 min-w-0 sm:flex-row sm:flex-wrap sm:items-center sm:gap-x-2 sm:gap-y-1">
          <div class="flex items-center gap-2 min-w-0">
            <UserAvatar
              :avatar="post.author?.avatar"
              :resolved-avatar-url="post.author?.resolved_avatar_url"
              :seed="post.author?.username || authorName"
              :name="authorName"
              :title="post.author?.title || null"
              :size="20"
              :show-title="true"
            />
            <span class="font-medium text-foreground truncate">{{ authorName }}</span>
            <TitleBadge
              v-if="post.author?.title"
              :title="post.author?.title as { id?: number; name: string | Record<string, string>; icon?: string; color?: string }"
              size="sm"
            />
          </div>
          <div class="flex flex-wrap items-center gap-x-1.5 gap-y-1 min-w-0">
            <span
              v-if="publishedAt"
              class="hidden sm:inline shrink-0"
            >·</span>
            <!-- 紧凑卡片：日历图标在 <sm 隐藏（日期文本仍在），给作者名与徽章让出 22px -->
            <Calendar
              v-if="publishedAt"
              class="hidden sm:block size-3.5 shrink-0"
              aria-hidden="true"
            />
            <span
              v-if="publishedAt"
              class="shrink-0 tabular-nums"
            >{{ formatDate(publishedAt) }}</span>
            <PostLockBadge :post="post" />
            <PostMediaFlags :post="post" />
            <PostReadingTime :post="post" />
          </div>
        </div>
        <div class="flex items-center gap-2 sm:gap-3 shrink-0 sm:ml-auto">
          <span class="inline-flex items-center gap-1 tabular-nums">
            <Eye
              class="size-3.5 shrink-0"
              aria-hidden="true"
            />
            {{ views }}
          </span>
          <span class="inline-flex items-center gap-1 tabular-nums">
            <MessageCircle
              class="size-3.5 shrink-0"
              aria-hidden="true"
            />
            {{ commentsCount }}
          </span>
          <span class="inline-flex items-center gap-1 tabular-nums">
            <Heart
              class="size-3.5 shrink-0"
              aria-hidden="true"
            />
            {{ likes }}
          </span>
        </div>
      </div>
    </div>
  </article>

  <article
    v-else-if="variant === 'feature'"
    class="card-surface lift-hover group min-w-0 overflow-hidden text-card-foreground grid grid-cols-1 md:grid-cols-[minmax(0,7fr)_minmax(0,5fr)]"
  >
    <NuxtLink
      v-if="coverImage"
      :to="postHref"
      class="relative block min-w-0 w-full aspect-[16/9] md:aspect-auto md:min-h-[300px] overflow-hidden bg-muted"
    >
      <img
        :src="coverImage"
        :alt="postTitle"
        width="1200"
        height="800"
        class="h-full w-full object-cover transition-transform duration-500 ease-out motion-safe:group-hover:scale-[1.03]"
        loading="lazy"
        decoding="async"
        sizes="(max-width: 768px) 100vw, 58vw"
        @error="handlePostCoverError($event, post)"
      >
      <span class="pointer-events-none absolute inset-x-0 bottom-0 h-24 bg-gradient-to-t from-black/15 to-transparent opacity-70" />
    </NuxtLink>

    <div class="flex min-w-0 flex-col justify-center gap-2.5 p-4 sm:gap-3 sm:p-6 md:p-8">
      <div class="flex items-center gap-2 flex-wrap min-w-0">
        <CategoryBadge
          v-if="categoryName"
          :color="categoryColor"
          :icon="post.category?.icon ?? null"
          :label="categoryName"
          :to="categoryLink"
          class="shrink-0"
        />
        <Badge
          v-if="isPinned"
          variant="default"
          class="ap-pinned-badge shrink-0"
        >
          {{ t('posts.pinned') }}
        </Badge>
        <!-- 特写卡片：标签横向滚动，窄屏不换行、不撑高卡片 -->
        <div class="flex items-center gap-2 flex-nowrap overflow-x-auto no-scrollbar min-w-0">
          <TagBadge
            v-for="tag in compactTags"
            :key="tag.id"
            :color="tag.color"
            :icon="tag.icon"
            :label="tag.name"
            :to="localeHref(`/tags/${tag.slug}`)"
            class="shrink-0"
          />
        </div>
      </div>

      <h2 class="font-display text-xl sm:text-2xl md:text-3xl font-bold leading-snug tracking-tight line-clamp-2 wrap-anywhere text-pretty group-hover:underline underline-offset-4 decoration-primary/50">
        <NuxtLink :to="postHref"><HighlightText
          :text="postTitle"
          :keyword="highlight"
        /></NuxtLink>
      </h2>

      <p class="text-muted-foreground leading-relaxed line-clamp-2 sm:line-clamp-3 md:text-[15px] wrap-anywhere">
        <HighlightText
          :text="excerptText"
          :keyword="highlight"
        />
      </p>

      <div class="mt-1 flex flex-wrap items-center gap-x-4 gap-y-2 text-xs text-muted-foreground">
        <div class="flex flex-wrap items-center gap-x-2 gap-y-1 min-w-0">
          <UserAvatar
            :avatar="post.author?.avatar"
            :resolved-avatar-url="post.author?.resolved_avatar_url"
            :seed="post.author?.username || authorName"
            :name="authorName"
            :title="post.author?.title || null"
            :size="24"
            :show-title="true"
          />
          <span class="font-medium text-foreground truncate">{{ authorName }}</span>
          <span
            v-if="publishedAt"
            class="shrink-0"
          >·</span>
          <span
            v-if="publishedAt"
            class="shrink-0 tabular-nums"
          >{{ formatDate(publishedAt) }}</span>
          <PostLockBadge :post="post" />
          <PostMediaFlags :post="post" />
          <PostReadingTime :post="post" />
        </div>
        <NuxtLink
          :to="postHref"
          class="inline-flex items-center gap-1 font-medium text-primary hover:underline underline-offset-4 ml-auto shrink-0"
        >
          {{ t('common.readMore') }}
          <ArrowRight
            class="size-3.5 shrink-0"
            aria-hidden="true"
          />
        </NuxtLink>
      </div>
    </div>
  </article>

  <article
    v-else
    class="card-surface lift-hover group min-w-0 overflow-hidden text-card-foreground flex h-full flex-col"
  >
    <NuxtLink
      v-if="coverImage"
      :to="postHref"
      class="block shrink-0 aspect-[16/9] overflow-hidden bg-muted relative"
    >
      <img
        :src="coverImage"
        :alt="postTitle"
        width="640"
        height="427"
        class="h-full w-full object-cover transition-transform duration-500 ease-out motion-safe:group-hover:scale-[1.03]"
        loading="lazy"
        decoding="async"
        fetchpriority="low"
        sizes="(max-width: 768px) 100vw, (max-width: 1024px) 50vw, 33vw"
        @error="handlePostCoverError($event, post)"
      >
      <!-- subtle bottom vignette so text/tags still work when no content overlay -->
      <span class="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-black/10 to-transparent opacity-70" />
    </NuxtLink>

    <header class="p-4 pb-0 sm:p-5 sm:pb-0">
      <!-- 分类 / 置顶：标题之前只放这两个强身份标记，保证每张卡片的标题起始位置一致；
           标签一律下移到摘要之后（见下方 tag 行），否则标签换行数不同会把标题逐张推低。 -->
      <div class="flex items-center gap-2 flex-wrap">
        <CategoryBadge
          v-if="categoryName"
          :color="categoryColor"
          :icon="post.category?.icon ?? null"
          :label="categoryName"
          :to="categoryLink"
        />
        <Badge
          v-if="isPinned"
          variant="default"
          class="ap-pinned-badge"
        >
          {{ t('posts.pinned') }}
        </Badge>
      </div>
      <h2 class="mt-2.5 sm:mt-3 font-display font-semibold leading-snug line-clamp-2 wrap-anywhere text-pretty group-hover:underline underline-offset-4 decoration-primary/50 text-lg sm:text-xl">
        <NuxtLink :to="postHref"><HighlightText
          :text="postTitle"
          :keyword="highlight"
        /></NuxtLink>
      </h2>
    </header>

    <div class="p-4 pt-2.5 flex-1 sm:p-5 sm:pt-3">
      <p class="text-muted-foreground leading-relaxed line-clamp-2 sm:line-clamp-3 wrap-anywhere">
        <HighlightText
          :text="excerptText"
          :keyword="highlight"
        />
      </p>
    </div>

    <!-- 标签：摘要之后、元信息之前，完整渲染（不截断），靠 footer 的 mt-auto 吸底。
         移动端用横向滚动单行（掘金/知乎模式）：窄屏 4 枚标签若换行会撑高 ~68px，
         横滑后卡片高度恒定，分类徽章已在标题上方保留主分类信息。 -->
    <div
      v-if="normalizedTags.length"
      class="px-4 pb-3.5 sm:px-5 sm:pb-4"
    >
      <div class="flex items-center gap-2 flex-nowrap overflow-x-auto no-scrollbar min-w-0">
        <TagBadge
          v-for="tag in normalizedTags"
          :key="tag.id"
          :color="tag.color"
          :icon="tag.icon"
          :label="tag.name"
          :to="localeHref(`/tags/${tag.slug}`)"
          class="shrink-0"
        />
      </div>
    </div>

    <footer
      class="mt-auto flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs text-muted-foreground px-4 py-3 border-t border-border/60 sm:px-5"
    >
      <div class="flex flex-wrap items-center gap-x-2 gap-y-1 min-w-0">
        <UserAvatar
          :avatar="post.author?.avatar"
          :resolved-avatar-url="post.author?.resolved_avatar_url"
          :seed="post.author?.username || authorName"
          :name="authorName"
          :title="post.author?.title || null"
          :size="24"
          :show-title="true"
        />
        <span class="font-medium text-foreground truncate">{{ authorName }}</span>
        <TitleBadge
          v-if="post.author?.title"
          :title="post.author?.title as { id?: number; name: string | Record<string, string>; icon?: string; color?: string }"
          size="sm"
        />
        <span
          v-if="publishedAt"
          class="shrink-0"
        >·</span>
        <Calendar
          v-if="publishedAt"
          class="hidden sm:block size-3.5 shrink-0"
          aria-hidden="true"
        />
        <span
          v-if="publishedAt"
          class="shrink-0 tabular-nums"
        >{{ formatDate(publishedAt) }}</span>
        <PostLockBadge :post="post" />
        <PostMediaFlags :post="post" />
        <PostReadingTime :post="post" />
      </div>
      <div class="flex items-center gap-2 sm:gap-3 shrink-0">
        <span class="inline-flex items-center gap-1 tabular-nums">
          <Eye
            class="size-3.5 shrink-0"
            aria-hidden="true"
          />
          {{ views }}
        </span>
        <span class="inline-flex items-center gap-1 tabular-nums">
          <MessageCircle
            class="size-3.5 shrink-0"
            aria-hidden="true"
          />
          {{ commentsCount }}
        </span>
        <span class="inline-flex items-center gap-1 tabular-nums">
          <Heart
            class="size-3.5 shrink-0"
            aria-hidden="true"
          />
          {{ likes }}
        </span>
      </div>
    </footer>
  </article>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { Calendar, Eye, Heart, MessageCircle, ArrowRight } from '@lucide/vue'
import { Badge } from '~~/components/ui/badge'
import UserAvatar from '~~/components/UserAvatar.vue'
import TitleBadge from '~~/components/TitleBadge.vue'
import PostMediaFlags from '~~/components/PostMediaFlags.vue'
import PostLockBadge from '~~/components/PostLockBadge.vue'
import PostReadingTime from '~~/components/PostReadingTime.vue'
import { useI18n } from 'vue-i18n'
import TagBadge from '~~/components/TagBadge.vue'
import CategoryBadge from '~~/components/CategoryBadge.vue'
import HighlightText from '~~/components/HighlightText.vue'
import { useI18nHelpers } from '~~/composables/useI18nHelpers'
import { handlePostCoverError, postCoverUrl, POST_COVER_CARD, POST_COVER_DETAIL } from '~~/lib/post-cover'

type PostCardVariant = 'default' | 'compact' | 'feature'

interface TagLike {
  id: number | string
  name: string | Record<string, string>
  slug: string
  color?: string | null
  icon?: string | null
}

interface Props {
  post: {
    id: number | string
    slug: string
    title: string | Record<string, string>
    /** null 是合法值：后台把摘要清空后落库就是 null，卡片按"无摘要"渲染。 */
    excerpt?: string | Record<string, string> | null
    cover_image?: string
    coverImage?: string
    category?: {
      id: number | string
      name: string | Record<string, string>
      slug: string
      color?: string | null
      icon?: string | null
    }
    tags?: TagLike[]
    author?: {
      id: number | string
      name?: string
      nickname?: string
      username?: string
      avatar?: string
      /** 后端解析链产出的代理头像 URL，优先级高于 avatar */
      resolved_avatar_url?: string | null
      title?: {
        id?: number
        name: string | Record<string, string>
        icon?: string
        color?: string
      } | null
    }
    created_at?: string
    published_at?: string
    publishedAt?: string
    updated_at?: string
    views?: number
    views_count?: number
    comments_count?: number
    commentsCount?: number
    likes_count?: number
    likesCount?: number
    is_pinned?: boolean
    /** 媒体存在性三位（批次 #120）：列表口带出，地址仍只在详情口回。 */
    has_audio?: boolean
    has_video?: boolean
    has_embed?: boolean
    /** 预计阅读分钟数（批次 #136）：后端持久化列，列表与详情共用同一个数。 */
    reading_time?: number | null
    /** 这篇是否需要访问密码（批次 #139）：只带存在性，密码哈希从不进列表载荷。 */
    is_password_protected?: boolean | null
  }
  variant?: PostCardVariant
  /** 命中关键词（搜索结果页传入）：标题与摘要里的命中片段包成 <mark>；空串＝不高亮。 */
  highlight?: string
}

const props = withDefaults(defineProps<Props>(), {
  variant: 'default',
  highlight: ''
})

const { t } = useI18n()
const { resolveLocalized, formatDate } = useI18nHelpers()
const { localeHref } = useLocaleLink()

// 无封面文章不再留白：回落到按文章标识派生的 picsum seed 图（篇篇不同、同篇恒定）；
// 外链加载失败由 @error 兜底切站内占位封面。
// 通栏特写占满整行宽，回落图仍取卡片尺寸会糊，故按变体选尺寸
const coverImage = computed(() => postCoverUrl(
  props.post,
  props.variant === 'feature' ? POST_COVER_DETAIL : POST_COVER_CARD
))
const publishedAt = computed(() => props.post.published_at || props.post.publishedAt || props.post.created_at || '')
const views = computed(() => props.post.views ?? props.post.views_count ?? 0)
const commentsCount = computed(() => props.post.comments_count ?? props.post.commentsCount ?? 0)
const likes = computed(() => props.post.likes_count ?? props.post.likesCount ?? 0)
const isPinned = computed(() => props.post.is_pinned === true)
const authorName = computed(() => {
  const a = props.post.author
  return a?.nickname || a?.name || a?.username || 'Anonymous'
})

const categoryName = computed(() => resolveLocalized(props.post.category?.name))
const categoryColor = computed(() => props.post.category?.color ?? null)

/** 分类 chip 跳转目标：与标签 chip 同构，都走各自独立详情页（/categories/x 与 /tags/x）。 */
const categoryLink = computed(() => {
  const slug = props.post.category?.slug
  return slug ? localeHref(`/categories/${slug}`) : undefined
})

const postTitle = computed(() => resolveLocalized(props.post.title))
const postExcerpt = computed(() => resolveLocalized(props.post.excerpt))
/** 摘要缺失时回落占位文案；高亮组件只收纯文本，两处都必须先落成字符串。 */
const excerptText = computed(() => postExcerpt.value || t('post.noExcerpt'))
const postHref = computed(() => localeHref(`/posts/${props.post.slug}`))

/** 把 tags 解析为"i18n aware + 已解析 color"的扁平数组。 */
const normalizedTags = computed<Array<{ id: number | string, slug: string, name: string, color: string | null, icon: string | null }>>(() => {
  if (!props.post.tags?.length) return []
  return props.post.tags.map(t => ({
    id: t.id,
    slug: t.slug,
    name: resolveLocalized(t.name),
    color: t.color ?? null,
    icon: t.icon ?? null
  })).filter(t => t.name.trim().length > 0)
})

/** 紧凑卡片：最多 4 个 Tag，避免挤占正文空间。 */
const compactTags = computed(() => normalizedTags.value.slice(0, 4))
</script>
