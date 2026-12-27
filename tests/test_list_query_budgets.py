"""文章、插件列表和跨相册批量操作的查询预算与返回值契约。"""

from contextlib import contextmanager
from datetime import datetime

from sqlalchemy import event, select, text

from backend.api.gallery import admin_delete_photos_batch
from backend.api.plugins import list_admin_plugins
from backend.models.core import SiteConfig
from backend.models.extensions import Plugin
from backend.models.gallery import Album, Photo


@contextmanager
def _statements(db):
    statements = []
    engine = db.bind.sync_engine

    def record(conn, cursor, statement, parameters, context, executemany):
        statements.append(statement)

    event.listen(engine, "before_cursor_execute", record)
    try:
        yield statements
    finally:
        event.remove(engine, "before_cursor_execute", record)


async def test_plugin_page_batches_settings_and_isolates_bad_rows(db_session, staff_user):
    """只取本页配置，保留默认值、假值覆盖和单项容错。"""
    for i in range(8):
        properties = {"enabled": {"default": True}, "limit": {"default": 5}}
        db_session.add(
            Plugin(
                slug=f"demo-{i}",
                name=f"Demo {i}",
                site_id=1,
                version="1.0",
                folder="demo",
                settings_schema={"properties": "invalid" if i == 3 else properties},
            )
        )
    db_session.add_all(
        [
            SiteConfig(key="plugin_settings:demo-0", value='{"enabled":false,"limit":0}'),
            SiteConfig(key="plugin_settings:demo-1", value="{"),
            SiteConfig(key="plugin_settings:demo-2", value="[]"),
            SiteConfig(key="plugin_settings:demo-6", value='{"limit":99}'),
        ]
    )
    await db_session.flush()
    with _statements(db_session) as queries:
        result = await list_admin_plugins(db_session, staff_user, None, "demo", 1, 5)
    assert result["total"] == 8 and result["has_next"]
    assert [item.slug for item in result["data"]] == [f"demo-{i}" for i in range(5)]
    defaults = {"enabled": True, "limit": 5}
    assert [item.settings for item in result["data"]] == [
        {"enabled": False, "limit": 0},
        defaults,
        defaults,
        None,
        defaults,
    ]
    assert len(queries) <= 3  # 总数、插件页、当页设置
    with _statements(db_session) as queries:
        empty = await list_admin_plugins(db_session, staff_user, None, "demo", 3, 5)
    assert not empty["data"]
    assert len(queries) <= 2


async def test_batch_delete_recounts_many_albums_in_constant_round_trips(db_session, staff_user):
    """同时覆盖删空、部分删除、计数漂移与未涉及的相册。"""
    db_session.add_all(Album(id=i, title=str(i), photo_count=9) for i in range(1, 11))
    await db_session.flush()
    db_session.add_all(Photo(id=i, album_id=i, url="/a") for i in range(1, 11))
    db_session.add_all(Photo(id=i + 10, album_id=i, url="/b") for i in range(1, 10, 2))
    await db_session.flush()
    with _statements(db_session) as queries:
        result = await admin_delete_photos_batch(db_session, staff_user, [*range(1, 10), 2, 99])
    assert result["deleted_count"] == 9
    assert result["missing_ids"] == [99]
    counts = await db_session.scalars(select(Album.photo_count).order_by(Album.id))
    assert counts.all() == [1, 0, 1, 0, 1, 0, 1, 0, 1, 9]
    assert len(queries) <= 4  # 照片投影、删除、相册与剩余数量、批量更新


async def test_search_counts_matches_once_before_limiting_candidates(client, db_session, test_user):
    """总数必须覆盖候选上限之外的匹配项，正文条件只查一次。"""
    from backend.models.blog import Post

    db_session.add_all(
        Post(
            title={"zh": "文档"},
            content={"zh": "needle" if i < 55 else "other"},
            views=(i * 7) % 55,
            created_at=datetime(2025, 1, 1),
            slug=f"document-{i}",
            author_id=test_user.id,
            status="published",
        )
        for i in range(56)
    )
    await db_session.flush()
    for keyword, total in (("needle", 55), ("absent", 0)):
        with _statements(db_session) as queries:
            response = await client.get(
                "/api/blog/posts",
                params={"search": keyword, "page_size": 5, "page": 2, "sort": "popular"},
            )
        assert response.status_code == 200
        body = response.json()
        assert body["total"] == total and body["total_pages"] == total // 5
        assert len(body["items"]) == (5 if total else 0)
        if total:
            assert [item["views"] for item in body["items"]] == [49, 48, 47, 46, 45]
        assert sum(" LIKE " in sql.upper() for sql in queries) == 1


async def test_recommendations_only_load_candidate_tags_for_personalization(
    db_session, test_user, test_tag
):
    """匿名和无历史的读者只需加载本页标签，有偏好时仍应提升匹配文章的排名。"""
    from backend.models.blog import Post, PostViewHistory
    from backend.services.recommendation import RecommendationService

    posts = [
        Post(
            title={"zh": str(i)},
            content={"zh": "内容"},
            slug=f"rec-{i}",
            status="published",
            author_id=test_user.id,
            views=i,
            tags=[test_tag] if i == 0 else [],
        )
        for i in range(3)
    ]
    db_session.add_all(posts)
    await db_session.flush()
    service = RecommendationService(db_session)
    for user_id in (None, test_user.id):
        with _statements(db_session) as queries:
            data = await service.get_recommended_posts(user_id=user_id, page_size=1)
        assert data["total"] == 3
        assert not any("FROM post_tags " in sql and " JOIN " not in sql for sql in queries)
        if user_id:
            assert data["items"][0].id == posts[2].id

    db_session.add(PostViewHistory(user_id=test_user.id, post_id=posts[0].id))
    await db_session.flush()
    data = await service.get_recommended_posts(user_id=test_user.id, page_size=2)
    assert data["items"][0].id == posts[0].id
    assert data["items"][0].tags == [test_tag]


async def test_equal_scores_keep_post_order_across_query_plans(db_session, test_user):
    """同分时保留原先按文章 id 分组的次序，不能由数据库的索引扫描方向决定。"""
    from backend.models.blog import Post
    from backend.services.recommendation import RecommendationService

    posts = [
        Post(
            title={"zh": str(i)},
            content={"zh": "内容"},
            slug=f"tie-{i}",
            author_id=test_user.id,
            status="published",
            published_at=datetime(2025, 1, 1),
        )
        for i in range(4)
    ]
    db_session.add_all(posts)
    await db_session.flush()
    service = RecommendationService(db_session)
    await db_session.execute(text("PRAGMA reverse_unordered_selects=ON"))
    try:
        hot = await service.get_hot_posts(limit=3)
        recommended = await service.get_recommended_posts(user_id=test_user.id, page_size=3)
    finally:
        await db_session.execute(text("PRAGMA reverse_unordered_selects=OFF"))
    assert hot == posts[:3]
    assert recommended["items"] == posts[:3]


async def test_similar_scores_candidates_with_bounded_queries(db_session, test_post, test_tag):
    """同标签和同分类都能入选，候选打分走有上限的批量查询，最终卡片带齐关系。"""
    from backend.models.blog import Post, post_tags
    from backend.services.recommendation import RecommendationService

    anchor_id = test_post.id
    await db_session.execute(post_tags.insert().values(post_id=anchor_id, tag_id=test_tag.id))
    db_session.add_all(
        Post(
            title=test_post.title if i < 2 else {"zh": "其它主题"},
            content=test_post.content if i < 2 else {"zh": "无关内容"},
            excerpt=test_post.excerpt if i < 2 else None,
            slug=f"candidate-{i}",
            author_id=test_post.author_id,
            category_id=None if i == 0 else test_post.category_id,
            tags=[test_tag] if i == 0 else [],
            status="published",
        )
        for i in range(40)
    )
    await db_session.flush()
    db_session.expunge_all()
    loaded = []

    def count_posts(session, instance):
        if isinstance(instance, Post):
            loaded.append(instance.id)

    event.listen(db_session.sync_session, "loaded_as_persistent", count_posts)
    try:
        with _statements(db_session) as queries:
            cards = await RecommendationService(db_session).get_similar_posts(anchor_id, limit=2)
    finally:
        event.remove(db_session.sync_session, "loaded_as_persistent", count_posts)
    assert [p.slug for p in cards] == ["candidate-0", "candidate-1"]
    assert cards[0].tags[0].slug == "python" and cards[1].category is not None
    assert cards[0].author.username == "testuser"
    assert set(p.id for p in cards).issubset(set(loaded))
    assert len(queries) <= 6


async def test_ranked_posts_keep_live_counts_and_flags(client, db_session, test_post, staff_user):
    """热榜和推荐即使命中 id 缓存也读取实时计数，点赞与评论不能相乘。"""
    from backend.models.blog import Comment, Post, post_likes

    anchor = Post(
        title={"zh": "相关"},
        content={"zh": "内容"},
        slug="related",
        status="published",
        author_id=staff_user.id,
        category_id=test_post.category_id,
    )
    db_session.add(anchor)
    test_post.post_type = "note"
    test_post.audio = "/test.mp3"
    await db_session.flush()

    async def check(path, expected):
        with _statements(db_session) as queries:
            response = await client.get(path, params={"lang": "en"})
        assert response.status_code == 200
        data = response.json()
        rows = data if isinstance(data, list) else data["items"]
        row = next(item for item in rows if item["id"] == test_post.id)
        assert (row["likes_count"], row["comments_count"]) == expected
        assert row["title"] == "Test Post" and row["post_type"] == "note" and row["has_audio"]
        return [sql for sql in queries if "FROM post_likes" in sql or "FROM comments" in sql]

    paths = [
        "/api/blog/posts/hot",
        "/api/blog/posts/recommended",
        f"/api/blog/posts/{anchor.id}/similar",
    ]
    for path in paths:
        await check(path, (0, 0))
    await db_session.execute(
        post_likes.insert(),
        [{"post_id": test_post.id, "user_id": uid} for uid in (test_post.author_id, staff_user.id)],
    )
    db_session.add_all(
        Comment(post_id=test_post.id, content="hi", author_name="Reader", active=i < 3)
        for i in range(4)
    )
    await db_session.flush()
    for path in paths:
        assert len(await check(path, (2, 3))) == 1


async def test_my_likes_filters_by_reader_but_counts_all_likes(
    client, db_session, auth_headers, test_post, staff_user
):
    """外层点赞关系只筛当前读者，内层互动统计仍按整篇文章计数。"""
    from backend.models.blog import Comment, Post, post_likes

    other = Post(
        title={"zh": "另一篇"},
        content={"zh": "内容"},
        slug="liked-by-staff-only",
        author_id=staff_user.id,
        status="published",
    )
    db_session.add(other)
    await db_session.flush()
    await db_session.execute(
        post_likes.insert(),
        [
            {"post_id": test_post.id, "user_id": test_post.author_id},
            {"post_id": test_post.id, "user_id": staff_user.id},
            {"post_id": other.id, "user_id": staff_user.id},
        ],
    )
    db_session.add_all(
        Comment(post_id=pid, content="hi", author_name="Reader", active=active)
        for pid, active in [(test_post.id, True), (test_post.id, False), (other.id, True)]
    )
    await db_session.flush()
    with _statements(db_session) as queries:
        response = await client.get("/api/blog/users/me/likes", headers=auth_headers)
    assert response.status_code == 200
    body = response.json()
    assert body["total"] == 1
    (item,) = body["items"]
    assert (item["id"], item["likes_count"], item["comments_count"]) == (test_post.id, 2, 1)
    assert sum("FROM post_likes" in sql or "FROM comments" in sql for sql in queries) == 2


async def test_toggle_like_only_touches_current_reader(
    db_session, test_post, test_user, staff_user
):
    """首次点击也可能是取消。保留其他读者的点赞，不能为切换状态加载正文或用户列表。"""
    from backend.api.blog import toggle_like
    from backend.models.blog import Post, post_likes

    await db_session.execute(
        post_likes.insert(),
        [{"post_id": test_post.id, "user_id": u.id} for u in (test_user, staff_user)],
    )
    test_post.hot_score = 12
    await db_session.flush()
    db_session.autoflush = False
    for liked, score in ((False, 7), (True, 12)):
        with _statements(db_session) as queries:
            response = await toggle_like(test_post.id, test_user, db_session)
        assert len(queries) <= 5
        assert all("users." not in sql and "posts.content" not in sql for sql in queries)
        assert response.liked is liked
        assert response.likes_count == (2 if liked else 1)
        readers = await db_session.scalars(
            select(post_likes.c.user_id).where(post_likes.c.post_id == test_post.id)
        )
        assert set(readers) == ({staff_user.id, test_user.id} if liked else {staff_user.id})
        assert (
            await db_session.scalar(select(Post.hot_score).where(Post.id == test_post.id)) == score
        )


async def test_view_reads_like_state_without_loading_content(
    db_session, test_post, test_user, staff_user
):
    """首次及再次补记只需一条 SELECT，个人状态与其他读者的点赞隔离。"""
    from backend.api.blog import record_post_view
    from backend.models.blog import post_likes

    for reader, expected in ((staff_user, (False, 1)), (test_user, (True, 2))):
        await db_session.execute(
            post_likes.insert().values(post_id=test_post.id, user_id=reader.id)
        )
        with _statements(db_session) as queries:
            result = await record_post_view(test_post.id, test_user, db_session)
        assert (result.liked, result.likes_count) == expected
        assert sum(sql.startswith("SELECT") for sql in queries) == 1
        assert all("posts.content" not in sql for sql in queries)


async def test_post_repository_fetches_current_stats_without_followup_counts(db_session, test_post):
    """仓储的详情和摘要保留零值、缺失行和现有字段。"""
    from backend.models.blog import Comment, post_likes
    from backend.repositories.post import PostRepository

    repo = PostRepository(db_session)
    assert await repo.get_post_stats(-1) == {"views": 0, "likes": 0, "comments": 0}
    assert await repo.get_post_detail(-1) == {}
    await db_session.execute(
        post_likes.insert().values(post_id=test_post.id, user_id=test_post.author_id)
    )
    db_session.add(Comment(post_id=test_post.id, content="hi", author_name="A", active=False))
    await db_session.flush()
    with _statements(db_session) as queries:
        stats = await repo.get_post_stats(test_post.id)
    assert stats == {"views": test_post.views, "likes": 1, "comments": 0}
    assert len(queries) == 1
    with _statements(db_session) as queries:
        detail = await repo.get_post_detail(test_post.id)
    assert len(queries) <= 2  # 文章与单值关系、标签
    assert detail["post"] is test_post and detail["category"].id == test_post.category_id
    assert detail["like_count"] == 1 and detail["comment_count"] == 0
