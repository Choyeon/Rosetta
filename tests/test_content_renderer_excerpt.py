"""内容渲染管线回归测试。

聚焦 render_excerpt 的 filter 链返回值必须被采用：
历史上这里误判了入参 excerpt（恒为 str）而非 result，
导致 the_excerpt / post.excerpt 两个钩子的返回值被丢弃。
"""

from __future__ import annotations

import pytest

from backend.core.hooks import add_filter, remove_hooks_for_plugin
from backend.services.content_renderer import render_excerpt


@pytest.mark.asyncio
async def test_render_excerpt_uses_filter_chain_result():
    plugin = "test-excerpt-filter-chain"

    def upper(value, **_):
        return value.upper()

    add_filter("the_excerpt", upper, plugin=plugin)
    try:
        out = await render_excerpt("hello world")
        assert out == "HELLO WORLD"
    finally:
        remove_hooks_for_plugin(plugin)


@pytest.mark.asyncio
async def test_render_excerpt_empty_input_passthrough():
    assert await render_excerpt("") == ""
    assert await render_excerpt(None) is None
