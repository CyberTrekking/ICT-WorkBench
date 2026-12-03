#!/usr/bin/env sh
# 项目工具链环境：source 本文件以补齐 Rust PATH（~/.cargo/bin 未随 shell 自动加载）
# 用法： . /Users/CyberTrek/Coding/WorkBench/scripts/env.sh
#
# 所有验收命令必须写成：. scripts/env.sh && cargo test ...
# 原因：非交互 shell 不加载 ~/.cargo/env，cargo 不在 PATH 上（AGENTS.md 附录 J）。
if [ -d "$HOME/.cargo/bin" ]; then
  case ":$PATH:" in
    *":$HOME/.cargo/bin:"*) ;;
    *) export PATH="$HOME/.cargo/bin:$PATH" ;;
  esac
fi
