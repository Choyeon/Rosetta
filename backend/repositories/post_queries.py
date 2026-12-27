"""文章列表、详情和推荐共用的 SQL 表达式与关联加载策略。"""

from sqlalchemy import func, select
from sqlalchemy.orm import InstrumentedAttribute, Load, joinedload, selectinload
from sqlalchemy.sql.elements import Label

from backend.models.blog import Comment, Post, post_likes
from backend.models.user import User


def post_engagement_counts(
    post_id: int | InstrumentedAttribute[int] = Post.id,
) -> tuple[Label[int], Label[int]]:
    """按文章索引分别计数，避免点赞和评论联接产生乘积。单篇查询可直接传 id。"""
    likes = select(func.count()).where(post_likes.c.post_id == post_id)
    comments = select(func.count()).where(Comment.post_id == post_id, Comment.active.is_(True))
    # 我的点赞列表的外层也包含 post_likes，只有 Post 可以与外层关联。
    return (
        likes.correlate(Post).scalar_subquery().label("likes_count"),
        comments.correlate(Post).scalar_subquery().label("comments_count"),
    )


def post_card_relations() -> tuple[Load, ...]:
    """随文章联查单值关系，标签单独批量预取，保持分页每篇一行。"""
    return (
        joinedload(Post.author).joinedload(User.title),
        joinedload(Post.category),
        selectinload(Post.tags),
    )
