"""API 测试共用的响应解包函数，兼容直接返回的数据与带 data 字段的响应。"""

from typing import Any


def unwrap_data(body: Any) -> Any:
    """有 data 字段就原样取值，包括空列表和 None。"""
    if isinstance(body, dict) and "data" in body:
        return body["data"]
    return body


def unwrap_payload_or_empty_dict(body: Any) -> Any:
    """仅在 success 和 data 同时存在时解包，空值按空字典处理。"""
    if isinstance(body, dict) and "data" in body and "success" in body:
        return body["data"] or {}
    return body or {}
