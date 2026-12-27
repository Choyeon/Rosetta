"""前后端契约测试共用的 OpenAPI 读取与源码目录扫描。"""

import os
from collections.abc import Set
from pathlib import Path

from backend.main import app


def api_operations() -> set[str]:
    """返回前端使用的五种 HTTP 方法在生成文档里的操作名。"""
    return {
        f"{verb.upper()} {path}"
        for path, item in app.openapi()["paths"].items()
        for verb in ("get", "post", "put", "patch", "delete")
        if item.get(verb) is not None
    }


def source_files(
    root: Path, suffixes: Set[str], *, extra_excludes: Set[str] = frozenset()
) -> list[Path]:
    """在进入子目录前剔除依赖和构建产物，保留每组守卫自己的扫描范围。"""
    excluded = {
        "node_modules",
        ".output",
        ".nuxt",
        "dist",
        ".cache",
        "__pycache__",
    } | extra_excludes
    paths = []
    for folder, dirs, files in os.walk(root):
        dirs[:] = [name for name in dirs if name not in excluded]
        for file in files:
            path = Path(folder) / file
            if path.suffix in suffixes and path.is_file():
                paths.append(path)
    return paths


def config_sources(root: Path) -> list[Path]:
    """配置项退役记录会在文档里点名旧字段，仅核对运行时源码。"""
    return source_files(
        root, {".ts", ".vue", ".json", ".py"}, extra_excludes={"docs", "scripts_tmp"}
    )
