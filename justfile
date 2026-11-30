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
