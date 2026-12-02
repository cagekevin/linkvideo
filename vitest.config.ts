import { defineConfig } from "vitest/config";

/** 只跑纯函数单测：不加载 React、不连 Tauri、不碰 DOM。 */
export default defineConfig({
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
