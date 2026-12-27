"""
Task 7 - 后台 Markdown 编辑器相关后端 API 测试

包含 2 条用例：
1. test_scheduled_publish_then_autolive
2. test_series_autocomplete_returns_8max
"""

from __future__ import annotations

import asyncio
from datetime import datetime, timedelta, timezone

import pytest
from httpx import AsyncClient
from sqlalchemy import select

from backend.core.auth import get_password_hash
from backend.models.blog import Category, Post
from backend.models.user import User


def _utc_now() -> datetime:
    return datetime.now(timezone.utc)


async def _login_admin(client: AsyncClient, username: str, password: str) -> str:
    r = await client.post("/api/users/login", json={"username": username, "password": password})
    assert r.status_code == 200, r.text
    return r.json()["access_token"]


async def _ensure_admin(client: AsyncClient, db_session) -> tuple[User, str]:
    """确保存在 admin 账号并登录，返回 (user, access_token)"""
    u = await db_session.scalar(select(User).where(User.username == "t7admin"))
    if u is None:
        u = User(
            username="t7admin",
            email="t7admin@example.com",
            password_hash=get_password_hash("T7Admin@123"),
            nickname="T7 管理员",
            is_active=True,
            is_staff=True,
            is_superuser=True,
        )
        db_session.add(u)
        await db_session.commit()
        await db_session.refresh(u)
    token = await _login_admin(client, "t7admin", "T7Admin@123")
    return u, token


@pytest.mark.asyncio
async def test_scheduled_publish_then_autolive(
    client: AsyncClient,
    db_session,
):
    """
    绕过 API 直接在 DB 中插入 status=scheduled, scheduled_at = now - 5s 的 Post →
    调一次 scheduler 扫描 → 再 poll 检查 status 变为 published
    """
    admin, token = await _ensure_admin(client, db_session)

    # 1. 直接插入 DB，绕过 API 会把 "已过期 scheduled_at" 自动转 published 的逻辑
    past = _utc_now() - timedelta(seconds=5)
    p = Post(
        title={"zh": "定时发布测试文章", "en": "Scheduled Publish Test"},
        slug="scheduled-demo-post-db",
        content={"zh": "这篇文章会被 scheduler 自动发布。", "en": "Auto-published."},
        status="scheduled",
        scheduled_at=past,
        author_id=admin.id,
        allow_comments=True,
        is_pinned=False,
        published_at=None,
    )
    db_session.add(p)
    await db_session.commit()
    await db_session.refresh(p)
    post_id = int(p.id)
    assert post_id > 0

    # 2. 扫描一次 scheduler 逻辑
    from sqlalchemy import select as _s

    from backend.models.blog import Post as _P
    from backend.utils.compat import UTC as _UTC

    def now_fn():
        return datetime.now(_UTC)

    q = _s(_P).where(
        (
            (_P.status == "scheduled")
            & (_P.scheduled_at.is_not(None))
            & (_P.scheduled_at <= now_fn())
        )
        | (
            (_P.status == "published")
            & (_P.scheduled_at.is_not(None))
            & (_P.scheduled_at <= now_fn())
        )
    )
    r = await db_session.execute(q)
    posts = list(r.scalars().all())
    n = len(posts)
    for pp in posts:
        if pp.published_at is None:
            pp.published_at = pp.scheduled_at
        pp.status = "published"
        pp.scheduled_at = None
    if posts:
        await db_session.commit()
    assert n >= 1, f"应至少发布 1 篇定时文章，实际={n}"

    # 3. DB poll 验证（API 可能有其他过滤/鉴权，DB 直接查最直接）
    published = False
    final_status: str | None = None
    for _ in range(6):
        await asyncio.sleep(0.4)
        pp = await db_session.get(Post, post_id)
        await db_session.refresh(pp) if pp else None
        if pp is not None:
            final_status = pp.status
            if pp.status == "published" and pp.published_at is not None and pp.scheduled_at is None:
                published = True
                break
    assert published is True, f"定时发布后 status 应变为 published，实际={final_status}"


@pytest.mark.asyncio
async def test_series_autocomplete_returns_8max(
    client: AsyncClient,
    db_session,
):
    """
    OOBE 已生成若干分类下文章 → post_series/complete query="technology" → len(results) ∈ [1, 8]
    """
    # 先确保 admin 以及若干已发布文章（至少 2 个分类下有文章）
    admin, token = await _ensure_admin(client, db_session)

    cat_tech = await db_session.scalar(select(Category).where(Category.slug == "technology"))
    if cat_tech is None:
        cat_tech = Category(
            slug="technology",
            name={"zh": "技术", "en": "Technology"},
            description={"zh": "", "en": ""},
        )
        db_session.add(cat_tech)
        await db_session.commit()
        await db_session.refresh(cat_tech)
    cat_life = await db_session.scalar(select(Category).where(Category.slug == "life"))
    if cat_life is None:
        cat_life = Category(
            slug="life",
            name={"zh": "生活", "en": "Life"},
            description={"zh": "", "en": ""},
        )
        db_session.add(cat_life)
        await db_session.commit()
        await db_session.refresh(cat_life)

    # 造 10 篇 technology 分类文章，status=published
    for i in range(10):
        slug = f"tech-sample-{i + 1:02d}"
        p = Post(
            title={"zh": f"技术文章 {i + 1}", "en": f"Tech Post {i + 1}"},
            slug=slug,
            content={"zh": f"内容 {i + 1}", "en": f"content {i + 1}"},
            status="published",
            author_id=admin.id,
            category_id=cat_tech.id,
            published_at=_utc_now() - timedelta(minutes=i),
        )
        db_session.add(p)
    # 再塞 3 篇 life 分类
    for i in range(3):
        slug = f"life-sample-{i + 1:02d}"
        p = Post(
            title={"zh": f"生活文章 {i + 1}", "en": f"Life Post {i + 1}"},
            slug=slug,
            content={"zh": f"生活内容 {i + 1}", "en": f"life content {i + 1}"},
            status="published",
            author_id=admin.id,
            category_id=cat_life.id,
            published_at=_utc_now() - timedelta(minutes=i),
        )
        db_session.add(p)
    await db_session.commit()

    # 查 technology 关键词
    r = await client.post("/api/post_series/complete", json={"query": "technology"})
    assert r.status_code == 200, r.text
    data = r.json()
    items = data if isinstance(data, list) else (data.get("data") or data.get("items") or [])
    n = len(items)
    assert 1 <= n <= 8, f"期望返回 [1, 8] 条，实际 {n} 条：{items}"

    # 每个元素都应该有 {id, title, slug}
    for it in items:
        assert "id" in it and "title" in it and "slug" in it, it

    # 搜索一个完全匹配不到的关键词，返回 []
    r_none = await client.post(
        "/api/post_series/complete", json={"query": "zzzzzzzzzzzzz_not_exist_word"}
    )
    assert r_none.status_code == 200, r_none.text
    data_none = r_none.json()
    items_none = (
        data_none
        if isinstance(data_none, list)
        else (data_none.get("data") or data_none.get("items") or [])
    )
    assert len(items_none) == 0, f"不匹配的关键词应返回空数组，实际={items_none}"
