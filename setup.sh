#!/usr/bin/env bash
# 一键安装 link-video 的前后端开发环境（参考 Tauri 官方脚手架）。
# 用法：在仓库根目录执行 `bash setup.sh`。
set -euo pipefail

echo "==> [1/3] 前端依赖（npm install）"
npm install

echo "==> [2/3] Tauri CLI 版本检查"
npx tauri --version

echo "==> [3/3] Rust 工具链检查"
rustc --version
cargo --version

echo "==> 完成。启动开发：npm run tauri dev"
