// 把「首次打开必读.txt」放到 macOS 安装包旁边。
//
// 为什么不放进 bundle.resources：那里会落到 `.app/Contents/Resources`，
// 用户在 DMG 里根本看不到（plan 12 §0.8）。所以出包后由这个脚本把文件复制到
// `bundle/dmg/` 与 `bundle/macos/`，跟产物并列。

import { copyFileSync, existsSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = dirname(here);
const source = join(root, "packaging", "macos", "首次打开必读.txt");
const bundle = join(root, "src-tauri", "target", "release", "bundle");

if (!existsSync(source)) {
  console.error(`缺少文件：${source}`);
  process.exit(1);
}

if (!existsSync(bundle)) {
  console.error(`还没出包：${bundle}\n先跑 npm run tauri build`);
  process.exit(1);
}

const folders = ["dmg", "macos"].map((name) => join(bundle, name));
const present = folders.filter((folder) => existsSync(folder));
if (present.length === 0) {
  console.error(`没找到 macOS 产物目录（找过：${folders.join("、")}）`);
  process.exit(1);
}

for (const folder of present) {
  const target = join(folder, "首次打开必读.txt");
  copyFileSync(source, target);
  console.log(`已放置：${target}`);
}

console.log(`\n下载包 = ${readdirSync(present[0]).length} 个文件（安装包 + 必读.txt）`);
