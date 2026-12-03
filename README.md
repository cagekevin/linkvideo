# link-video

Tauri 2 桌面应用：React / TypeScript 前端 + Rust 后端。

- 产品行为：`docs/PRD.md`
- 技术设计与分层：`docs/architecture.md`
- 工程约定：`docs/conventions.md`
- 文档冲突时谁赢：`docs/README.md`

## 开发环境

### macOS / Linux

```bash
bash setup.sh
npm run tauri dev
```

校验：

```bash
npm run build
cd src-tauri && cargo check && cargo test
```

### Windows

**不要**修改仓库目录的 ACL，**不要**修改目录的完整性级别（integrity level）。这两类机器级设置会让同一仓库在不同机器上行为不一致，测试也不应该依赖它们。

1. 优先把仓库放在普通用户目录，例如 `%USERPROFILE%\Documents\link-video`；不要放在盘符根目录、系统目录或受组策略控制的特殊目录。
2. 测试临时目录默认在 `src-tauri\target\test-tmp`（见 `src-tauri/src/adapters/test_support.rs`），不读 `%TEMP%` / `%TMP%`；临时目录与仓库同完整性级别，不再依赖系统临时目录的完整性设置。
3. 一条不需要改 ACL 或完整性级别的测试命令：

   ```powershell
   cd src-tauri; cargo test
   ```

4. 如果构建过程（链接器、rustc）仍需要临时目录，只对当前 PowerShell 会话把它指向仓库内：

   ```powershell
   $repo = (Get-Location).Path
   $env:TEMP = Join-Path $repo "src-tauri\target\test-tmp"
   $env:TMP = $env:TEMP
   New-Item -ItemType Directory -Force $env:TEMP | Out-Null
   cd src-tauri
   cargo test
   ```

   关掉窗口后环境变量自动失效；不改系统设置，也不影响其它项目。

5. 不需要管理员权限。若仍报 `Access is denied`，先确认当前用户对仓库目录有写权限；把完整错误和 `whoami /groups` 输出贴出来定位。不要用 `icacls` 给 `Everyone` 加 DENY，也不要用管理员权限改完整性级别。
6. 只读检查当前目录状态：

   ```powershell
   icacls .
   whoami /groups | findstr /i "Mandatory Label"
   ```

7. 如果编译 `ring` 报 MSVC `D8050`，修本机 MSVC / Windows SDK / 长路径 / 杀软；不要把 `reqwest` 换回 `native-tls`。TLS 后端固定 `rustls-tls`，不按机器切换。

### 常用命令

| 目的 | 命令 |
| --- | --- |
| 安装依赖 | `bash setup.sh` |
| 启动完整窗口 | `npm run tauri dev` |
| 前端类型检查 + 构建 | `npm run build` |
| Rust 检查 | `cd src-tauri && cargo check` |
| Rust 测试 | `cd src-tauri && cargo test` |
| 真实上游目录测试 | `cd src-tauri && LINKFOX_LIVE=1 cargo test --test catalog_live -- --ignored --nocapture` |
