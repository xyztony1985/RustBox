#!/usr/bin/env python3
"""从 CHANGELOG.md 提取指定版本的更新日志小节，作为 GitHub Release 说明。

用法：python3 .github/release_notes.py <版本号，如 0.3.50> <输出 markdown 文件>

规则（v0.3.50 起）：
- CHANGELOG.md 中 `## [<版本号>]` 开头的二级标题小节（到下一个 `## ` 标题或文件末尾为止），找不到时非零退出；
- Release 说明只保留按**功能**归类的「新增 / 优化 / 修复」三类：`调整` / `变更` / `改进` / `重构` 并入「优化」；
  「新增文件」（只是新增了哪些文件）、「测试」「文档」「说明」等非功能小节不进 Release 说明——新增文件不等于新增功能；
- 正文里与测试相关的条目（`cargo test` / `passed` / 单元测试 / 真窗口 / `drive_v*` 等）一并剔除；
- 页脚说明发布包内只有运行必备的 `rustbox.exe` 与 `WebView2Loader.dll`。
"""
import pathlib
import re
import sys

# 分类合并：CHANGELOG 标题 → Release 说明分类（None = 不进 Release 说明）
CATEGORY_MAP = {
    "新增": "新增",
    # 「新增文件」只是文件级清单，不算新增功能，不进 Release 说明（不在表里 = 丢弃）
    "优化": "优化",
    "调整": "优化",
    "变更": "优化",
    "改进": "优化",
    "重构": "优化",
    "修复": "修复",
}
CATEGORY_ORDER = ["新增", "优化", "修复"]

# 测试相关条目的特征（只用来剔除整条清单项，避免误删正常功能描述）
TEST_RE = re.compile(
    r"(cargo test --release|\d+\s+passed|单元测试\s*\d+\s*项|新增单元测试|项通过|真窗口实测|drive_v\d|\.tools/|自测|\bignored\b)"
)


def is_test_line(line: str) -> bool:
    return bool(TEST_RE.search(line))


def filter_block(lines: list[str]) -> list[str]:
    """剔除块内与测试相关的清单条目（含其缩进续行），其余原样保留。"""
    out: list[str] = []
    skip = False
    for ln in lines:
        stripped = ln.strip()
        is_top_bullet = ln.startswith("- ") or ln.startswith("* ")
        is_sub = ln.startswith("  ") and stripped.startswith(("- ", "* "))
        if is_test_line(ln) and (is_top_bullet or is_sub):
            skip = True
            continue
        if skip:
            # 跳过被剔除条目的缩进续行 / 空行；遇到新的顶层条目恢复
            if is_top_bullet:
                skip = False
            elif ln.startswith("  ") or not stripped:
                continue
            else:
                skip = False
        out.append(ln)
    # 去掉首尾空行
    while out and not out[0].strip():
        out.pop(0)
    while out and not out[-1].strip():
        out.pop()
    return out


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    ver, out_path = sys.argv[1], sys.argv[2]
    root = pathlib.Path(__file__).resolve().parent.parent
    lines = (root / "CHANGELOG.md").read_text(encoding="utf-8").splitlines()

    marker = f"## [v{ver}]"
    body: list[str] = []
    in_section = False
    for ln in lines:
        if ln.startswith("## "):
            in_section = ln.startswith(marker)
            continue
        if in_section:
            body.append(ln)

    if not any(ln.strip() for ln in body):
        print(f"错误：CHANGELOG.md 里没有找到版本 {ver} 的小节（需要 `{marker} - 日期` 标题）", file=sys.stderr)
        return 1

    # 按 `### 分类` 分块；保留类别按 CATEGORY_ORDER 输出
    blocks: dict[str, list[str]] = {}
    order: list[str] = []
    preamble: list[str] = []
    cur_cat: str | None = None
    cur_lines: list[str] = []

    def flush() -> None:
        nonlocal cur_lines
        if cur_cat is None:
            # 小节开头、任何 `###` 分类之前的正文
            if any(ln.strip() for ln in cur_lines):
                preamble.extend(filter_block(cur_lines))
        elif cur_cat:
            # 保留的分类（cur_cat == "" 表示测试 / 文档 / 说明等不进 Release 说明的小节，直接丢弃）
            filtered = filter_block(cur_lines)
            if any(ln.strip() for ln in filtered):
                if cur_cat not in blocks:
                    blocks[cur_cat] = []
                    order.append(cur_cat)
                blocks[cur_cat].extend(filtered)
        cur_lines = []

    for ln in body:
        if ln.startswith("### "):
            flush()
            title = ln[4:].strip()
            cur_cat = CATEGORY_MAP.get(title, "")
            continue
        cur_lines.append(ln)
    flush()

    parts: list[str] = []
    if preamble:
        parts.append("\n".join(preamble).strip())
    cats = [c for c in CATEGORY_ORDER if c in blocks] + [c for c in order if c not in CATEGORY_ORDER]
    for cat in cats:
        text = "\n".join(blocks[cat]).strip()
        if text:
            parts.append(f"### {cat}\n\n{text}")

    if not parts:
        print(f"错误：版本 {ver} 的小节里没有可发布的「新增 / 优化 / 修复」内容", file=sys.stderr)
        return 1

    text = "\n\n".join(parts)
    footer = (
        "\n\n---\n\n"
        f"**下载**：`RustBox-v{ver}-windows-x64.zip`（仅含运行必备的 `rustbox.exe` 与 `WebView2Loader.dll`；"
        "说明文档见仓库 `README.md` / `docs/DESIGN.md`）。默认检测到系统 WebView2 Runtime 即用 WebView2 引擎播放，"
        "`libmpv-2.dll` 与 `ffmpeg.exe` 为可选组件。SHA-256 校验值见 `SHA256SUMS.txt`。\n"
    )
    pathlib.Path(out_path).write_text(text + footer, encoding="utf-8")
    print(f"wrote {out_path}: {len(text)} chars (from {marker}, cats={cats})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
