#!/usr/bin/env python3
"""从 CHANGELOG.md 提取指定版本的更新日志小节，作为 GitHub Release 说明。

用法：python3 .github/release_notes.py <版本号，如 0.3.22> <输出 markdown 文件>

要求 CHANGELOG.md 中有 `## [<版本号>]` 开头的二级标题小节（到下一个 `## ` 标题或文件末尾为止）；
找不到时以非零状态退出，避免发出没有更新说明的 Release。
"""
import pathlib
import sys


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

    text = "\n".join(body).strip()
    if not text:
        print(f"错误：CHANGELOG.md 里没有找到版本 {ver} 的小节（需要 `{marker} - 日期` 标题）", file=sys.stderr)
        return 1

    footer = (
        "\n\n---\n\n"
        f"**下载**：`RustBox-v{ver}-windows-x64.zip` —— `rustbox.exe` + `WebView2Loader.dll` + 当前版本说明与设计文档；"
        "默认检测到系统 WebView2 Runtime 即用 WebView2 引擎播放，`libmpv-2.dll` 与 `ffmpeg.exe` 为可选组件。"
        "SHA-256 校验值见 `SHA256SUMS.txt`。\n"
    )
    pathlib.Path(out_path).write_text(text + footer, encoding="utf-8")
    print(f"wrote {out_path}: {len(text)} chars (from {marker})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
