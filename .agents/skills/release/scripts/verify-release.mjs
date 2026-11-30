#!/usr/bin/env node

/**
 * 发布前版本一致性校验（对齐 .github/workflows/ci.yml 的 preflight 规则，
 * 并额外校验两个 Cargo.lock 的本包版本——CI 不查但 bump-version.mjs 也不刷，易漏）
 *
 * 用法: node verify-release.mjs <version>
 * 示例: node verify-release.mjs 0.7.0
 * 退出码: 0 = 全部通过, 1 = 存在不一致
 */

import { readFileSync } from "fs";
import { resolve, dirname } from "path";
import { fileURLToPath } from "url";

// scripts/ → release/ → skills/ → .agents/ → 项目根，共上跳 4 级
const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
const version = process.argv[2];
if (!version || !/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(version)) {
  console.error("用法: node verify-release.mjs <version>");
  console.error("示例: node verify-release.mjs 0.7.0");
  process.exit(1);
}

let fail = 0;
const check = (label, ok, detail = "") => {
  console.log(`${ok ? "✓" : "✗"} ${label}${ok ? "" : ` — 实际为: ${detail}`}`);
  if (!ok) fail++;
};
const read = (rel) => readFileSync(resolve(root, rel), "utf8");

console.log(`\n🔍 校验版本一致性 → ${version}\n`);

for (const f of ["package.json", "site/package.json", "docs/package.json", "src-tauri/tauri.conf.json"]) {
  const v = JSON.parse(read(f)).version;
  check(`${f}`, v === version, v);
}

const texts = [
  ["src-tauri/Cargo.toml", /^version = "([^"]+)"$/m],
  ["quantanote-cloud/Cargo.toml", /^version = "([^"]+)"$/m],
  ["quantanote-cloud/src/cli.rs", /#\[command\(version = "([^"]+)"\)\]/],
  ["quantanote-cloud/src/handlers/health.rs", /"version": "([^"]+)"/],
];
for (const [f, re] of texts) {
  const m = read(f).match(re);
  check(`${f}`, !!m && m[1] === version, m ? m[1] : "未匹配");
}

for (const [f, pkg] of [["src-tauri/Cargo.lock", "quanta-note"], ["quantanote-cloud/Cargo.lock", "quantanote-cloud"]]) {
  const m = read(f).match(new RegExp(`name = "${pkg}"\\r?\\nversion = "([^"]+)"`));
  check(`${f} (${pkg})`, !!m && m[1] === version, m ? m[1] : "未匹配");
}

for (const f of ["docs/public/config/site.yaml", "docs/public/config/site.en.yaml"]) {
  check(`${f} footer`, read(f).includes(`version: "v${version}"`), `缺少 version: "v${version}"`);
}
for (const f of ["site/src/components/Hero.tsx", "site/src/components/DownloadCTA.tsx"]) {
  check(`${f}`, read(f).includes(`v${version}`), `缺少 v${version} 字样`);
}

const cl = read("CHANGELOG.md");
const dated = new RegExp(`^## \\[${version.replace(/\./g, "\\.")}\\] - \\d{4}-\\d{2}-\\d{2}`, "m").test(cl);
check("CHANGELOG.md 日期段", dated, `缺少 ## [${version}] - YYYY-MM-DD 段`);

console.log(fail === 0 ? `\n✅ 全部通过，满足 CI preflight\n` : `\n❌ ${fail} 处不一致，先修复再发布\n`);
process.exit(fail === 0 ? 0 : 1);
