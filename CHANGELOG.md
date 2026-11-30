# Changelog

本文件记录 QuantaNote 的版本更新历史。格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)。

## [0.6.0] - 2026-11-30

### 新增

- 多格式导出：单篇笔记支持 Markdown / HTML / PDF（typst 排版）/ PNG 长图导出，新增导出菜单与导出对话框；记录库支持多选笔记批量导出 Markdown ZIP
- WebDAV 同步：同步后端新增 WebDAV（支持坚果云等服务），快照历史保留最近 5 份并可在设置卡片查看，ETag 乐观锁防止多设备并发覆盖，远端附件随删除记录一并清理；同步设置新增 WebDAV 配置卡片与真实连接测试（逐级建目录 + 错误透传）
- 本地向量知识库（RAG）：AI 笔记问答接入本地 embedding 模型（bge-small-zh-v1.5，candle 离线推理），全文 + 向量混合检索自动为回答引用笔记上下文；模型缺失时自动退化为关键词检索；模型下载支持多源回退（自定义镜像 → HuggingFace → hf-mirror）、断点续传与取消
- 笔记级 RAG 排除：属性面板新增"参与全库问答"开关（frontmatter `rag: false`），索引层跳过并清理向量、检索层兜底过滤，标记随同步与导出保留
- 设置页新增"知识库"分区：检索开关与参数（topK / minScore）、模型下载 / 本地导入 / 镜像配置、索引统计与详情列表（单篇补建、跳转笔记）
- 检索命中详情：聊天引用 chips 可展开查看命中片段、来源徽标（向量 / 关键词 / 混合）与相似度
- 云端自托管简化：quantanote-cloud 支持 `QN_REDIS_MODE=memory` 进程内存后端，docker-compose.self 单容器即可部署
- 数据库迁移 v16：笔记向量表与聊天消息引用列

### 变更

- PDF / Markdown ZIP 导出移至后台线程执行，导出期间界面不再冻结，并增加"正在生成"提示
- 同步拉取的笔记自动增量进入向量索引；回收站删除 / 恢复联动向量清理
- Markdown 导出在 frontmatter 写入 `tags:` 字段（Obsidian 约定，已有 tags 不覆盖）
- 状态栏显示笔记真实总数（此前恒显列表截断的 50 条）
- HTML 导出内嵌 KaTeX 样式、PDF / HTML 导出标注 mermaid 渲染限制、PNG 长图超高自动降采样

### 修复

- 修复移动端导出到 exports/ 因父目录缺失失败（保存命令自动创建目录）
- 修复 WebDAV"测试连接"恒显示成功（改为真实探测并透传错误原因）
- 修复已下载的 embedding 模型在设置页显示"未下载 / undefined"（序列化字段名错位）
- 修复设置页知识库分区打开卡顿（索引详情仅取 frontmatter 区、全盘扫描命令移至后台线程）
- 修复 WebDAV 自动同步不启动与并发冲突时空转全量重传（单次尝试 + CAS 失败重试 + 无变更跳过）
- 修复同步拉取的笔记不进全文检索与向量索引
- 修复 Rust 单元测试并行运行挂起（锁守卫自死锁）

## [0.5.0] - 2026-10-23

### 新增

- 应用级右侧 Dock：属性/标签/描述/目录/AI 问答五面板，图标列贴应用右缘切换，宽度可拖拽调节并记忆
- AI 笔记问答升级为 ChatGPT 式聊天：流式打字机输出、多会话管理、模型切换、上下文压缩（自动+手动）、引用其他笔记、导出 Markdown、会话级系统提示词与温度
- 预览抽屉共享 Dock（属性/描述只读、标签可管理）；阅读抽屉顶部操作分组与悬浮渐显
- 属性徽章语义配色（状态/优先级/截止日期/标签），摘要截断可展开
- 设置页重构：七分区导航 + 行式设计系统 + 模型管理/API 密钥/WebDAV 配置对话框

### 变更

- 编辑器与预览内容宽度同基准对齐；去卡片化边框，仅保留 Dock 分割线
- 面板开关改为 PanelRight 图标与侧栏文案；AI 输出上限放宽（max_tokens 4096）
- 数据库迁移 v12-v15：聊天消息/会话/压缩摘要表

### 修复

- 修复浅色模式下 AI 聊天文本不可见与气泡底色不协调
- 修复 Modal 自动聚焦抢占输入、AI 输入被误清空、更多菜单被 Dock 遮挡
- 修复阅读抽屉宽度基准错误导致预览内容过窄
- 修复设置页文本截断与右侧值未对齐

## [0.4.0] - 2026-08-19

### Added

- 内容宽度控制和文档大纲，改善长文档与宽表格阅读体验
- 跨平台系统剪贴板支持和复制/粘贴结果提示
- 表格插入与已有表格调整面板，支持行数、列数和列对齐
- Markdown 富文本渲染覆盖 Mermaid、Flowchart、数学公式、脚注、定义列表和 HTML
- 双语使用文档、故障排查文档和发布验收文档

### Changed

- 摘要输入框改为固定尺寸
- 表格工具栏提示根据光标位置显示“插入表格”或“调整表格”
- 编辑器滚动和图表渲染保持稳定，避免重复初始化和闪烁
- CI 发布流程增加版本、签名、更新清单和发布资产校验

### Fixed

- 修复点击表格面板后编辑器失去光标导致表格无法插入的问题
- 修复已有表格无法调整属性的问题
- 修复 Windows 原生剪贴板历史记录无法识别部分复制内容的问题
- 修复正式构建中图表运行时资源缺失的问题

### Compatibility

- Windows 使用原生剪贴板路径，可配合 `Win + V`
- macOS/Linux 使用平台可用的剪贴板 API，不依赖 Windows Clipboard History
- Android 发布 ARM64 APK

## [0.3.0] - 2026-05-28

### Added

- Android 移动端适配：底部导航栏、移动端平台检测、返回键处理
- Android CI 构建工作流（GitHub Actions），自动构建签名 APK 并上传至 Release
- Android capabilities 配置（mobile.json）
- 移动端 UI 组件：BottomTabBar、移动端专属布局适配
- Toast 通知组件（ToastContainer）
- 数据导入导出功能增强
- 日志系统优化（native log 支持）
- Modal 组件单元测试
- 退出确认与自动更新逻辑优化

### Changed

- 升级 Tauri 2.11、Vite 7、Vitest 4、React 19.1 等核心依赖
- 命令面板（CommandPalette）交互优化
- 文档编辑器页面（DocumentEditorPage）性能改进
- 库页面（LibraryPage）筛选和布局优化
- 设置页面（SettingsPage）新增移动端相关配置
- 全局样式和主题系统调整

## [0.2.3] - 2026-05-12

### Added

- 悬浮球功能：收起时 64x64 球体，展开时 300x300 径向菜单，支持快速笔记、搜索等操作
- 悬浮球设置项：透明度调节、窗口置顶、开关控制，状态持久化
- 快速笔记独立窗口（QuickNotePage），支持 Markdown 编辑
- 完整中英文国际化支持
- 悬浮球相关单元测试

## [0.2.2] - 2026-05-11

### Fixed

- 修复桌面端更新器公钥配置被占位符覆盖，导致下载更新后签名校验失败的问题。
- 更新关于页的更新错误提示，签名校验失败时显示明确原因。

## [0.2.1] - 2026-05-11

### Changed

- 升级 rusqlite 0.31→0.35、thiserror 1→2、hashlink 0.9→0.10
- 同步状态管理改用 `Result` 替代 `unwrap`，改善错误传播
- CI concurrency 分组独立命名，避免 docs/site 部署互相取消

### Added

- 密码长度（≥8位）、标签颜色、记录类型等输入验证
- 同步 diff 模块单元测试（冲突策略、跨表 ID、哈希确定性等）
- PR Check workflow（仅手动触发）

### Fixed

- 前端 TopBar 兼容非 Tauri 环境（浏览器预览不再报错）
- 标签加载状态管理，fetchTags 正确设置 loading/error
- 删除账号异常时显示错误提示而非静默失败
- 编辑器搜索高亮改用 DOM API，移除 innerHTML 替换
- SettingsPage 开关组件添加 role="switch" 和 aria-checked 无障碍属性

## [0.2.0] - 2026-05-05

### Added

#### 账号管理
- 新增个人资料页面，支持查看和修改昵称
- 修改密码功能，独立模态框输入旧密码和新密码
- 删除账号功能，需输入邮箱二次确认，服务端自动清理关联数据
- 未登录状态下账号入口引导用户配置服务器或登录

#### 云同步增强
- Token 刷新竞态条件修复，并发请求共享同一刷新 Promise
- 同步状态指示器显示上次同步时间
- Redis 键命名空间 `qn-cloud:` 前缀，支持多应用共享 Redis 实例
- 环境变量分隔符统一为双下划线 `__`（如 `DATABASE__HOST`）
- Rust HTTP 请求日志补全 URL 全路径输出

#### 云服务端部署
- Docker 多阶段构建镜像 (rust:1.85 + debian:bookworm-slim)
- docker-compose 编排 (PostgreSQL 17 + Redis 7 + quantanote-cloud)
- .env.example 全量环境变量模板
- GitHub Actions CI 推送 Docker 镜像到阿里云 ACR
- 启动配置日志新增 Email 模块打印

#### 文档站
- 文档站配置补齐缺失字段 (sidebar collapseControl、toc collapseControl、reading fullscreen、backend)
- 新增 GitHub Actions 自动部署文档到 GitHub Pages
- 设置页文档按钮链接到 GitHub Pages 文档站

#### 其他
- 设置页关于按钮添加图标 (GitHub / BookOpen / MessageSquare)
- `pnpm bump` 脚本支持自动更新 SettingsPage.tsx 中的版本号
- reqwest 连接日志级别调整为 Warn，减少噪音输出
- 服务端邮件配置模块 (EmailConfig / EmailService)

### Fixed

- 修复修改密码接口返回空响应导致前端误判为失败
- 修复删除账号 422 错误 (DeleteUserRequest 字段默认值)
- 修复删除账号外键约束失败 (关联数据删除顺序调整)
- 修复环境变量单下划线分隔符无法映射嵌套配置

## [0.1.0] - 2026-05-02

### Added

#### 笔记编辑
- Markdown 笔记编辑器，基于 Vditor IR 模式，支持快捷键工具栏
- 全文查找替换 (Ctrl+F / Ctrl+H)，支持区分大小写
- 编辑器通过 forwardRef 暴露 getValue/focus 方法

#### 搜索与组织
- 全文搜索 (FTS5 + trigram 双引擎)，支持中文子串检索
- 标签管理系统 (CRUD + 多对多关联 + 筛选)
- 列表项显示标签，最多 3 个，超出显示 +N
- 命令面板 (Ctrl+K) 全局快速搜索
- 搜索结果使用项的摘要字段显示
- 文档摘要功能，自动提取内容前 10 个字符
- 记录标题工具函数，优先使用 Markdown 标题作为记录名称

#### 版本管理
- 版本历史记录 (创建/预览/恢复)
- 版本 Diff 对比，支持选择两个版本进行差异比较
- 编辑器内容变更时自动创建版本快照

#### 附件管理
- 附件上传与管理，支持图片/音频/视频/PDF/文本预览
- 附件路径采用相对路径存储

#### 数据导入导出
- JSON 格式数据导入导出 (含附件)
- ZIP 格式选择性导出/导入 (可选标签、附件、版本历史)
- 导出前显示数据大小预估

#### 自动备份
- 定时自动备份，可配置备份间隔和保留数量
- 备份管理器，支持查看、删除历史备份
- 手动触发即时备份

#### 界面与主题
- 深色/浅色主题切换，跟随系统或手动设置
- 自定义强调色 (内置 + 自定义取色器)
- 字体本地化，自定义正文字体/等宽字体及字号
- 文本选中色与强调色同步
- 全局 Toast 通知系统
- React Error Boundary 防止组件渲染错误导致白屏
- 加载状态 UI，骨架屏 + 搜索 spinner

#### 系统集成
- 系统托盘，支持最小化/关闭到托盘
- 系统托盘右键菜单 (显示主窗口/快速记录/退出)
- 开机自启动设置
- 数据库路径显示与一键打开数据目录
- 支持隐藏启动模式

#### 设置中心
- 通用设置 (主题/字体/字号/强调色)
- 数据管理 (数据库信息/优化/导入导出)
- 备份管理 (自动备份配置/手动备份)
- SQL 日志诊断 (可配置日志输出到控制台/文件)
- 快捷键说明
- 应用设置统一存储到 SQLite (替代 localStorage)

#### 开发者体验
- CI/CD 自动化构建，推送 tag 时自动构建 Windows/Linux/macOS 安装包
- E2E 测试覆盖 (Playwright + Page Object 模式)
- Rust 后端单元测试 (commands/services/repositories)
- SQL 日志可配置输出 (控制台/文件/pretty 格式)
- Vditor 资源预加载优化启动性能

### Fixed

- 修复发布构建产物缺少 Vditor 本地资源导致编辑器加载中文语言包 404 的问题
- 修复编辑器粘贴事件丢失和版本比较尾部空白问题
- 修复预览区域 Ctrl+C 复制被全局快捷键拦截的问题
