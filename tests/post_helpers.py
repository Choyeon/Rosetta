"""文章归档与缓存失效测试共用的准备步骤。"""

from starlette.requests import Request

from backend.core.cache import cache, make_cache_key


async def seed_stale_post_caches(slug: str) -> tuple[str, str]:
    """确认详情和列表均有旧值，防止失效断言在缓存本来就为空时通过。"""
    detail_key = make_cache_key("post", slug, "zh")
    list_key = make_cache_key("posts", "list", "zh")
    await cache.set(detail_key, {"stale": True}, ttl=600)
    await cache.set(list_key, {"stale": True}, ttl=600)
    assert await cache.get(detail_key) is not None
    assert await cache.get(list_key) is not None
    return detail_key, list_key


def archive_request() -> Request:
    """为每次归档查询创建独立的匿名请求。"""
    return Request(
        {
            "type": "http",
            "asgi": {"version": "3.0"},
            "method": "GET",
            "path": "/api/blog/archive",
            "headers": [],
            "query_string": b"",
            "client": ("127.0.0.1", 50000),
            "server": ("127.0.0.1", 8000),
            "scheme": "http",
        }
    )
