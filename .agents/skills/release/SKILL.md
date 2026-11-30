---
name: release
description: QuantaNote 一键发布新版本：版本号同步、CHANGELOG、测试验证、两段式提交、打 tag 触发 CI 发布与验收。只要用户提到发布新版本、发版、出新版本、release、升级到 x.y.z、打 tag 发布，即使没有说"发布"二字（如"准备出 0.7.0"），也应使用本流程。
---

# QuantaNote 发布新版本

按七阶段顺序执行。**阶段 4 的 commit 与阶段 5 的 tag 推送是确认门**：必须先向用户展示方案并获得确认才能执行（用户习惯：commit 由用户触发）。全程用中文向用户汇报。

## 阶段 0：发布决策（用户可跳过）

若存在未解决项（真机验证、已知妥协），列出并询问是否接受为已知问题随版发布。用户明确跳过则直接进阶段 1。近期已知问题清单见项目记忆 `v06-release-gaps`。

## 阶段 1：验证当前工作区

工作区有未提交改动时（通常情况），先全绿再谈发布：

```bash
# Rust（双 crate，AGENTS 规约：改完必须 check + fmt）
cargo fmt --manifest-path src-tauri/Cargo.toml && cargo check --manifest-path src-tauri/Cargo.toml
cargo fmt --manifest-path quantanote-cloud/Cargo.toml && cargo check --manifest-path quantanote-cloud/Cargo.toml

# 前端单测：只跑与改动相关的测试文件（pnpm，不用 npm）
pnpm vitest run <相关.test.tsx 文件...>

# E2E 前先编译 debug 二进制（wdio 启动 src-tauri/target/debug/quanta-note.exe）
cargo build --manifest-path src-tauri/Cargo.toml

# E2E：只跑相关规格；--spec 可重复传多个，逗号分隔无效
pnpm wdio run e2e-tests/wdio.conf.js --spec e2e-tests/specs/a.e2e.js --spec e2e-tests/specs/b.e2e.js
```

E2E 长任务用后台运行并落盘完整日志（`> /tmp/e2e-xxx.log 2>&1`），wdio 经管道截断会丢失失败归属。

**提交前必须跑图谱检查**（AGENTS.md 硬性要求）：

```bash
node .gitnexus/run.cjs detect-changes --scope all --repo .
```

评级 HIGH/CRITICAL 时必须向用户明示风险与缓解依据（测试全绿），不得静默提交。评级 UNKNOWN 的符号不能用"零调用"当安全证据。

UI 改动导致 E2E 失败时：先修 E2E（含 page object 与 waits.js），修完重跑全部相关规格。测试坑速查见项目记忆 `testing-conventions`（wdio v9 waitForHidden 幻影、SettingsRow 行定位谓词、分区文案漂移）。

## 阶段 2：版本号同步

```bash
# 覆盖 10 处（两个 Cargo.lock 与 CHANGELOG 除外）
node scripts/bump-version.mjs <X.Y.Z>

# 刷新两个 Cargo.lock 中的本包版本（bump 脚本不覆盖 lock，必漏）
cargo check --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path quantanote-cloud/Cargo.toml

# 校验全部 14 个版本点 + CHANGELOG 段（对齐 CI preflight，额外查 lock）
node .agents/skills/release/scripts/verify-release.mjs <X.Y.Z>
```

CHANGELOG 段此时还未写，verify-release 会报该项失败——属于预期，阶段 3 完成后重跑应全绿。也可先写 CHANGELOG 再校验。

## 阶段 3：CHANGELOG

在 `CHANGELOG.md` 头部（上一个版本段之前）插入日期段，中文模板，小节顺序"新增/变更/修复"：

```markdown
## [X.Y.Z] - YYYY-MM-DD

### 新增
- 功能级条目，面向用户视角，平台名/技术名词保留英文

### 变更
### 修复
```

素材来源：`git log --oneline <上个tag>..HEAD` 的提交信息 + 项目记忆中的修复清单。

## 阶段 4：两段式提交（确认门）

**先向用户展示两个 commit 的归属方案，确认后执行。**

- commit 1 `fix: ...`（或 feat）：全部源码修复 + E2E 适配。**排除**版本文件：
  `package.json`、`site/package.json`、`docs/package.json`、`CHANGELOG.md`、`docs/public/config/site.yaml`、`site.en.yaml`、`site/src/components/Hero.tsx`、`DownloadCTA.tsx`、`quantanote-cloud/` 整目录、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tauri.conf.json`

  ```bash
  git add -A -- . ':!package.json' ':!site/package.json' ':!docs/package.json' ':!CHANGELOG.md' \
    ':!docs/public/config/site.yaml' ':!docs/public/config/site.en.yaml' \
    ':!site/src/components/Hero.tsx' ':!site/src/components/DownloadCTA.tsx' \
    ':!quantanote-cloud' ':!src-tauri/Cargo.toml' ':!src-tauri/Cargo.lock' ':!src-tauri/tauri.conf.json'
  ```

- commit 2 `chore(release): vX.Y.Z 版本号同步与更新日志`：上述排除的 14 个路径（`git add -A` 收尾）。

**混合文件陷阱**：`tauri.conf.json` 与 `src-tauri/Cargo.toml` 常同时含版本号与实质改动（devUrl、依赖增删），无法按文件拆分——归入 commit 2 并在提交信息用"附带："注明，避免事后溯源困惑。

## 阶段 5：推送与 tag（确认门）

```bash
git fetch origin && git status -sb          # 确认无分叉（只允许 ahead）
git ls-remote --tags origin | grep "v<X.Y.Z>"  # 必须为空，否则换版本号

git push origin master
git tag vX.Y.Z && git push origin vX.Y.Z    # 触发 ci.yml 的 Release 工作流
```

推送 tag 前检查残留草稿（历史坑：重复 force-push tag 会留下混杂资产的 draft）：

```bash
gh api repos/shenjianZ/QuantaNote/releases --jq '.[] | select(.draft) | {id, tag_name}'
# 有残留则删除：gh api -X DELETE repos/shenjianZ/QuantaNote/releases/<id>
```

tag 推送是**不可轻易撤销的对外动作**——把将触发的后果（发布工作流、公开 release 页）随确认一起告知用户。

## 阶段 6：CI 监控与验收

```bash
gh run list --limit 3                        # 找到 Release 工作流 run id
gh run watch <run-id> --exit-status --interval 20   # 后台运行，长任务
```

流程：preflight（版本/签名/Secret 校验）→ create-release（草稿，body = CHANGELOG 对应段 + RELEASE_GUIDE.md 替换 `__TAG__`）→ 四平台构建上传。全程 20–40 分钟。

验收清单（工作流结束后逐项核对）：

- [ ] preflight 通过（版本不一致会在此处失败，回来查 verify-release 漏项）
- [ ] release 页 8 个资产齐全：Windows exe/msi、macOS aarch64/x64 dmg、Linux AppImage/deb/rpm、Android apk
- [ ] 资产文件名含 `QuantaNote-vX.Y.Z-<平台>-<架构>` 前缀
- [ ] 官网（GitHub Pages 随 master 推送自动部署）Hero 与 footer 版本号
- [ ] 自动更新 `latest.json` 指向新版本

## 已知坑速查

| 现象 | 处置 |
|---|---|
| macOS 上传草稿偶发 404 | 重跑该 job 即可，无需排查 |
| Android 构建失败且涉及 tools 包 | setup-android 必须 v4（v3 装已下架的包必败），勿降级 |
| preflight 报某文件版本不匹配 | bump-version.mjs 漏网的第 13/14 处（两个 Cargo.lock），用 verify-release.mjs 定位 |
| 反复 force-push 同名 tag | 会留下资产混杂的 draft release——先删草稿再重推 |
| E2E 失败但手动操作正常 | 先怀疑等待器/定位器（testing-conventions 记忆第 6/7 条），用诊断规格逐秒 dump DOM 区分 |
| CI 日志出现 "Node.js 20 is deprecated ... pnpm/action-setup@v4" | 上游尚未发 node24 版（issue #182，宽限至 2026-03），警告可忽略勿动。其余 actions 的最小 node24 大版本（2026-11-30 实测 action.yml）：checkout/setup-node/cache = v5，**upload-artifact = v6**（v5 仍是 node20），**download-artifact = v7**（v5/v6 仍是 node20）；升完务必先装 pnpm 再跑 setup-node（v5 起默认 package-manager-cache=true 会急切定位 pnpm） |
