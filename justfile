#!/usr/bin/env just --justfile

default:
    @just --list

# 进入 Nix 开发环境
dev:
    nix develop

# 调试构建
build:
    cargo build


# 运行测试
test:
    cargo test


# 端到端防漂移验证（单元 + 渲染像素 + HiDPI + 饼图 + CLI + Noctalia）
e2e:
    bash scripts/e2e.sh
# 格式化检查
fmt:
    cargo fmt --check

# Lint
clippy:
    cargo clippy --all-targets -- -D warnings

# Nix 构建（含测试）
nix-build:
    nix build .#default --print-build-logs

# 更新 flake 输入
nix-update:
    nix flake update

clean:
    cargo clean

# 在隔离环境验收 TaiL 原生和 Web 窗口，输出截图、日志和离线报告
visual-check out='':
    python3 scripts/visual-check.py {{quote(out)}}

# 顺序验收两仓，生成一份总报告
visual-check-all voiceless='../voiceless' out='':
    python3 scripts/visual-check.py {{quote(out)}} --all {{quote(voiceless)}}
