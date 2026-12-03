#!/usr/bin/env sh
# 项目工具链环境：source 本文件以补齐 Rust PATH（~/.cargo/bin 未随 shell 自动加载）
# 用法： . /Users/CyberTrek/Coding/WorkBench/scripts/env.sh
if [ -d "$HOME/.cargo/bin" ]; then
  case ":$PATH:" in
    *":$HOME/.cargo/bin:"*) ;;
    *) export PATH="$HOME/.cargo/bin:$PATH" ;;
  esac
fi
