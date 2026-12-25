# 在 tvbox-rs 目录下使用： source scripts/env.sh
# 把本机 Rust 工具链与项目内置的 MinGW gcc 加入 PATH（用于编译；运行 bin/tvbox.exe 不需要它们）
TVBOX_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$TVBOX_ROOT/../.tools/mingw64/bin:$HOME/.cargo/bin:$PATH"
unset TVBOX_ROOT
