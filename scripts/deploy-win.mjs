#!/usr/bin/env node
/**
 * Windows 裸二进制部署：Tauri 官方流程出 exe → 复制到目标目录 → 校验哈希。
 *
 * 为什么不用 `cargo build --release`：直接 cargo 编出来的 exe 可能加载 devUrl，
 * 窗口里显示 `localhost 拒绝连接`。必须走 `tauri build --no-bundle` 才会内嵌前端。
 * 不做什么：不改目标目录的 data / logs / output / config，不生成安装包，不杀用户进程。
 */

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const DEFAULT_TARGET = 'D:\\project\\link';
const EXE = join(ROOT, 'src-tauri', 'target', 'release', 'link-video.exe');
const EXAMPLE = join(ROOT, 'src-tauri', 'resources', 'example.png');

const argv = process.argv.slice(2);
if (argv.includes('--help') || argv.includes('-h')) {
  console.log('用法：npm run deploy:win -- [目标目录]');
  console.log(`默认目标：${DEFAULT_TARGET}`);
  process.exit(0);
}

const target = resolve(argv[0] ?? DEFAULT_TARGET);
const fail = (message) => {
  console.error(`❌ ${message}`);
  process.exit(1);
};

if (!existsSync(EXAMPLE)) fail(`缺少示例图：${EXAMPLE}`);

// 目标 exe 正在运行时不覆盖：让用户自己关，脚本不替他杀进程。
if (process.platform === 'win32') {
  const listed = spawnSync('tasklist', ['/FI', 'IMAGENAME eq link-video.exe'], {
    encoding: 'utf8',
    shell: true,
  });
  if ((listed.stdout ?? '').toLowerCase().includes('link-video.exe')) {
    fail('link-video.exe 正在运行，关掉窗口后再部署');
  }
}

const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
console.log('① 构建裸 exe：tauri build --no-bundle');
const built = spawnSync(npm, ['run', 'tauri', 'build', '--', '--no-bundle'], {
  cwd: ROOT,
  stdio: 'inherit',
  shell: process.platform === 'win32',
});
if (built.status !== 0) fail(`构建失败，exit=${built.status}`);
if (!existsSync(EXE)) fail(`构建后没找到二进制：${EXE}`);

mkdirSync(target, { recursive: true });
mkdirSync(join(target, 'resources'), { recursive: true });

const dstExe = join(target, 'link-video.exe');
const dstExample = join(target, 'resources', 'example.png');
copyFileSync(EXE, dstExe);
copyFileSync(EXAMPLE, dstExample);

const hash = (path) => createHash('sha256').update(readFileSync(path)).digest('hex');
if (hash(EXE) !== hash(dstExe)) fail('复制后 exe 哈希不一致');

const config = join(target, 'data', 'config.json');
if (existsSync(config)) {
  const text = readFileSync(config, 'utf8');
  const stale = ['maxBusyRetries', 'models'].filter((key) => new RegExp(`"${key}"\\s*:`).test(text));
  if (stale.length > 0) {
    console.log(`⚠️  ${config} 含旧键 ${stale.join('、')}，启动会被拒绝；请手动删除或恢复备份。`);
  }
}

console.log('✅ 部署完成');
console.log(`   exe : ${dstExe} (${statSync(dstExe).size} bytes)`);
console.log(`   示例: ${dstExample} (${statSync(dstExample).size} bytes)`);
console.log(`   sha256: ${hash(dstExe)}`);
