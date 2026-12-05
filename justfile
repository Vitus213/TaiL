#!/usr/bin/env just --justfile

default:
    @just --list

# 进入 Nix 开发环境
dev:
    nix develop

# 调试构建
build:
    cargo build


# 编译 Rust-WASM 图表引擎
wasm:
    nix shell nixpkgs#lld -c rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib -C linker=wasm-ld -C opt-level=z -C lto=yes src/web/charts.rs -o src/web/charts.wasm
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
