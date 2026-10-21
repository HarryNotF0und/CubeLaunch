# CubeLaunch 交接文档（HANDOFF.MD）

> 最后更新：2026-10-22（新 Logo、Windows 安装包、中国大陆镜像）。新的 agent 只读本文件即可接手。
> 所有“实测”结论都来自本机真实运行（Windows 11 Pro 10.0.26200，i7-14650HX，32 GB 内存，JDK 21.0.6 Temurin，网络约 0.8–1 MB/s）。

## 1. 产品目标与范围

Minecraft Java 版启动器：启动快、资源占用低、实例隔离可靠、安装稳定、易用。简体中文优先。
优先级：P0 实例隔离 + 原版/加载器安装 + 真实启动 → P1 Java/内存/账户/下载引擎 → P2 内容平台与依赖解析 → P3 整合包、备份、迁移、日志诊断等扩展。

## 2. 技术栈与关键决策

| 层 | 选择 | 原因 |
| --- | --- | --- |
| 桌面壳 | Tauri 2（WebView2） | 安装包小、内存占用低，Rust 后端适合下载/校验/进程管理 |
| 前端 | React 19 + TypeScript + Vite 8 | 生态成熟；Radix UI 原语（无样式，自写 CSS 设计系统）+ lucide 图标 + TanStack Query/Virtual + zustand |
| 后端 | Rust（tokio、reqwest 0.13 rustls、rusqlite bundled、zip 9、keyring 4） | 所有耗时工作都在后台任务中 |
| 存储 | SQLite（`PRAGMA user_version` 前向迁移） | 结构化数据、事务、迁移 |
| 凭据 | 系统凭据管理器（keyring v1 API，长值自动分块，Windows 单条上限 2560 B） | 令牌不落盘到普通文件 |

关键决策：
- **版本与实例分离**：`shared/` 下只读共享（versions/libraries/assets/runtimes），`instances/<名称>/minecraft` 为实例游戏目录。
- **加载器 jar 命名**：加载器版本把原版 jar 硬链接/复制为 `versions/<loaderId>/<loaderId>.jar`，因为 NeoForge 用 `-DignoreList=...,${version_name}.jar` 按文件名识别游戏 jar。
- **Forge/NeoForge 安装**：不运行官方安装器 GUI，而是读取 `install_profile.json`，下载库、提取安装器内 `maven/`，执行客户端 processors 并校验输出 SHA-1——与官方安装器同样的步骤。
- **依赖兼容性双重校验**：Modrinth 依赖元数据没有版本范围，因此安装任务在文件进入实例前读取 jar 内的 `fabric.mod.json` / `mods.toml` / `neoforge.mods.toml`，检查 `depends`/`breaks` 版本谓词；不满足时自动尝试依赖的较旧版本（最多 10 个），仍不满足则取消安装。这是实测发现的问题（Iris 1.8.8 要求 Sodium 0.6.x）后加入的。
- **游戏日志**：使用 Mojang 的 log4j 配置（同时修复旧版 Log4Shell），解析 XML 事件；强制 `-Dstdout.encoding=UTF-8`（及 `sun.stdout.encoding`），并按字节读取、有损解码，防止中文 Windows 下 GBK 输出导致读取中断（实测 NeoForge 出现过）。
- **镜像**：设置中的下载源为 `official` 或 `china`（旧值 `bmclapi` 读取时自动转换为 `china`）。`china` 模式下，元数据与文件都优先走镜像：Mojang（piston-meta / launchermeta / piston-data / libraries / resources）、Fabric meta 与各加载器 Maven 走 BMCLAPI，Modrinth API 与 CDN 走 MCIM；每个请求都以官方 URL 作为后备。镜像主机出现连接错误、5xx、429 或重试耗尽时进入 10 分钟冷却（单个文件 404 不算）。映射表与冷却逻辑在 `net.rs`（`china_mirror`、`candidate_urls`、`send`），`FileSpec::new` 自动带上候选地址。信任模型：镜像模式下元数据也来自镜像，文件仍按元数据中的哈希校验。Microsoft 认证与 CurseForge 从不经过镜像。NeoForge 版本列表改为读取标准 `maven-metadata.xml`（镜像也提供）。
- **OptiFine**：不自动下载（官网无 API、广告分发），用户选择本地文件。
- **Microsoft 登录**：设备码流程，公共客户端，无密钥；应用 ID 由用户在设置中填写。

## 3. 目录结构与入口

```text
src/                       前端
  main.tsx, App.tsx        入口、侧边栏、路由（zustand 状态路由）、拖拽导入、崩溃对话框
  lib/api.ts               所有 Tauri 命令的类型化封装（与 Rust 结构体一一对应）
  lib/hooks.ts             后端事件订阅（jobs://update、game://*、instances://changed）、通用 hooks
  lib/store.ts, i18n.ts, format.ts, clipboard.ts
  components/              ui.tsx（Button/Dialog/Confirm/Switch/Slider/Menu/Notice/InstanceIcon/ExtLink…）、
                           LaunchButton、VersionPicker、LoaderPicker、MemoryEditor、JavaSelect、Markdown（安全渲染）
  pages/                   Home、Instances、InstanceDetail、Discover、Downloads、Accounts、Settings
  pages/instance/          Overview、ContentTab（模组/光影/资源包）、Worlds、JavaMemory、Logs、Screenshots
  dialogs/                 CreateInstance、InstanceDialogs（重命名/复制/删除/导出）、ImportDialog、InstallPlan、DropHandler
src-tauri/src/             后端
  lib.rs                   模块注册、日志（脱敏）、bootstrap（状态 + 任务工厂 + 任务恢复）、命令注册
  commands.rs              系统/设置/版本/实例/任务/Java/账户/启动/日志/存档/服务器/截图命令
  commands_content.rs      内容平台/安装计划/已安装内容/完整性/整合包/迁移/OptiFine/缓存命令
  state.rs                 AppState（路径、DB、下载引擎、任务管理器、运行中游戏、Java 缓存）
  paths.rs                 目录布局、safe_join（防路径穿越）、目录名清理
  db.rs                    SQLite 与迁移；settings.rs 全局设置与实例覆盖（继承）
  download.rs              下载引擎；jobs.rs 任务系统（持久化、暂停/继续/取消/重试/重启恢复）；runners.rs 任务工厂
  meta/mojang.rs           版本清单、版本 JSON、规则、继承合并、库/natives 解析、Maven 坐标
  meta/loaders.rs          Fabric/Forge/NeoForge 版本列表与兼容性
  install.rs               安装流水线（原版、Java 运行时、Fabric、Forge/NeoForge processors、资源文件）
  java.rs                  Java 检测/选择/Mojang 运行时下载、内存推荐与告警
  launch/args.rs           启动参数生成；launch/mod.rs 预检、进程启动、日志、退出处理；launch/crash.rs 崩溃分析
  auth.rs, secrets.rs      账户（MSA/离线）、系统凭据存储
  content/                 mod.rs（类型/ContentSource trait）、modrinth.rs、curseforge.rs、resolver.rs（依赖解析）、
                           modmeta.rs（jar 内元数据与版本谓词）、install.rs（安装任务、光影运行环境检测）、local.rs（已安装内容同步/启用/卸载/回退）
  modpack.rs               .mrpack 导入导出、CurseForge 整合包导入
  transfer.rs              实例导入导出、从官方启动器/Prism/MultiMC/HMCL 扫描导入
  optifine.rs, backups.rs, archive.rs（安全解压）, redact.rs（脱敏）, net.rs（HTTP/代理/镜像/元数据缓存）
  bin/cubelaunch-cli.rs    开发者 CLI（真实端到端验证用）
scripts/ui-drive.mjs       开发用：通过 WebView2 远程调试口驱动真实窗口并截图
app-icon.svg               Logo 源文件（绿色圆角方块 + 白色方块图标）；`pnpm tauri icon app-icon.svg` 重新生成 src-tauri/icons/*，public/logo.svg 为界面侧边栏使用的同一文件
.github/workflows/build-windows.yml   GitHub Actions：构建并上传 Windows 安装包
```

## 4. 功能状态

### 已实现且实测（真实网络、真实游戏进程）
- 原版 1.21.1：创建实例、下载（约 920 MB，含 assets）、启动到主界面（声音引擎、纹理图集加载完成，debug 构建约 19.5 秒）。
- Fabric 1.21.1（loader 0.19.5）：安装 14 秒（复用共享缓存）；通过 Modrinth 安装 Iris（自动带 Sodium）、Mod Menu（自动带 Fabric API、Text Placeholder API）、光影包 Complementary Reimagined；启动到主界面。
- NeoForge 1.21.1（21.1.264）：安装器 processors 全部执行并通过 SHA-1 校验（95 秒）；启动到主界面，实时日志正常。
- jar 内依赖声明检查：实测把 Sodium 0.8.13 自动换成满足 Iris `0.6.x` 要求的 0.6.13，之后游戏正常启动。
- 实例隔离：模组只出现在目标实例的 `mods/`，原版实例 `mods/` 为空；游戏日志写入实例目录；系统 `%APPDATA%\.minecraft` 未被写入。
- 内存设置：实例覆盖 6144/1024 后启动参数为 `-Xmx6144m -Xms1024m`。
- 数据目录含中文与空格（`.dev-data/测试 数据`）、实例名含中文与空格：安装和启动均正常。
- 离线账户（UUID 与 Java `nameUUIDFromBytes` 一致）。
- Java 自动检测与按元数据选择（1.21.1 → Java 21）。
- 界面：主页、实例库、实例详情（概览/模组/光影/Java 与内存）、发现（真实 Modrinth 搜索与详情）、下载任务、账户、设置，在深色/浅色主题和 900×600 小窗口下截图检查。

- Forge 1.20.1（47.4.10，新格式安装器 + processors）：安装并启动到主界面（声音引擎，约 14 秒）；按元数据（需 Java 17+）选择了已安装的 Java 21。
- Mojang 官方 Java 运行时下载：`jre-legacy`（Java 8u51，192 个文件，约 150 MB）逐文件 SHA-1 校验后安装，并被检测为“启动器管理”的 Java。
- Modrinth 整合包：Fabulously Optimized 6.5.0（1.21.1 Fabric）从 Modrinth 版本直接安装为新实例：48 个模组全部按哈希识别，覆盖文件解压正确；启动到主界面（游戏日志“Game took 31.3 seconds to start”；日志中 Controlify 的 mixin 报错来自整合包本身，非致命）。
- .mrpack 导出：从上述实例导出，50 个文件以下载链接引用，再次检查（inspect）格式正确。
- release 构建：`pnpm tauri build` 生成 NSIS 安装包（按用户安装、内置 WebView2 引导程序、支持 `/S` 静默安装；已移除 MSI）；release 可执行文件实测启动（见第 9 节性能数据）。
- Windows 安装包实测（本机）：`/S /D=<目录>` 静默安装 2.4 秒完成，退出码 0，无管理员提示；写入当前用户的“应用和功能”卸载项与开始菜单文件夹；安装后的 cubelaunch.exe 可启动；`uninstall.exe /S` 卸载干净，`%APPDATA%\CubeLaunch` 用户数据保留。开发者 CLI 已通过 `cli` feature 排除在安装包外。未在干净虚拟机（无 WebView2）上验证 WebView2 自动安装。
- 中国大陆镜像：在 China 模式下实际经 BMCLAPI 获取 NeoForge 1.21.1（259 个版本）与 Fabric 1.21.1（255 个版本）的版本列表，且没有触发回退。为节省用户流量，没有经镜像做大文件下载测试。测试时 MCIM（Modrinth 镜像）对本机返回 503，因此 Modrinth 经镜像的路径只验证了“失败后自动回退官方源”的逻辑（单元测试），没有验证成功经镜像下载。

### 已实现未实测
- Microsoft 正版登录全流程（缺少已获 Mojang 批准的 Azure 应用 ID）；令牌刷新；所有权检查。
- CurseForge 搜索/安装/整合包导入（缺少 API Key）；无 Key 时的“未配置”状态已在界面确认。
- OptiFine 独立安装（LaunchWrapper + Patcher）与 Forge 下放入 mods（没有合法获取的 OptiFine 文件）。
- 旧版 Forge 安装器格式（`versionInfo`，≤1.12.2 早期构建）与旧版 natives 解压（1.12.2 及更早）：单元测试覆盖，未实际启动。
- 从官方启动器/Prism/MultiMC/HMCL 扫描导入（本机只有官方启动器的空目录）。
- 存档备份/恢复、截图、服务器收藏与“启动时加入”：单元测试或界面层面验证，未在游戏内验证。
- 经镜像的大文件下载（游戏本体、资源文件、模组 jar）、MCIM 成功路径、手动代理、限速：代码与单元测试，未在真实网络下验证（用户流量有限）。
- macOS / Linux：未构建、未运行。

### 部分实现
- 自动更新：只在设置“关于”中说明未启用；未集成 tauri-plugin-updater（需要更新源与签名私钥）。
- 国际化：简体中文完整，英文仅覆盖导航等少量字符串（`src/lib/i18n.ts`）。
- 搜索请求“过期取消”：前端以查询键丢弃过期结果，后端 HTTP 请求本身不会被中止。
- 崩溃分析：14 条基于日志证据的规则（`launch/crash.rs`），覆盖面有限。

## 5. 未完成 / 阻塞（按优先级）
1. **正版登录实测**（P0，阻塞：需要用户提供已获批准的 Azure 应用 ID）。步骤：设置 → 填写应用 ID → 账户 → Microsoft 登录 → 浏览器输入代码 → 启动游戏并确认多人游戏可用。
2. **代码签名与自动更新**（P1，阻塞：证书与更新服务器/签名密钥）。
3. **CurseForge 实测**（P1，阻塞：API Key）。
4. **OptiFine 实测**（P2，需用户从 optifine.net 下载文件）。
5. macOS/Linux 构建与验证（P2，需要对应机器）。
6. 英文翻译补全（P3）。

## 6. 命令

```bash
pnpm install                      # 安装前端依赖
pnpm tauri dev                    # 开发运行（建议 CUBELAUNCH_HOME=./.dev-data）
pnpm check                        # tsc + eslint + vitest
cd src-tauri && cargo test --lib  # Rust 单元/集成测试（需网络或凭据的测试用 -- --ignored 运行）
pnpm tauri build                  # 打包 NSIS 安装包（GitHub Actions 也会自动构建）
cd src-tauri && cargo run --features cli --bin cubelaunch-cli -- <list|create|repair|offline|args|launch|mod|content|set-memory|java|java-dl|pack-mr|export-mr|mirror|loaders>
```

真实 UI 驱动（开发用）：设置 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9223` 启动 `pnpm tauri dev`，再用 `node scripts/ui-drive.mjs steps.json`（步骤：eval / shot / wait / size / dark）。

## 7. 环境变量与外部服务（只列名称与获取方式）
- `CUBELAUNCH_HOME`：数据目录。
- `CUBELAUNCH_LOG`：日志级别（tracing EnvFilter 语法）。
- `CUBELAUNCH_CURSEFORGE_API_KEY`：CurseForge API Key（console.curseforge.com 申请）；也可在设置中保存到系统凭据管理器。
- Microsoft 应用（客户端）ID：Azure 门户 → 应用注册 → 账户类型“个人 Microsoft 账户”→ 身份验证中允许公共客户端流 → 通过 https://aka.ms/mce-reviewappid 申请 Minecraft API 权限。保存在 SQLite 设置中（不是密钥）。
- 便携模式：exe 同目录放 `portable.txt`。

## 8. 数据结构与位置
默认数据目录：Windows `%APPDATA%\CubeLaunch`。
- `cubelaunch.db`（schema v2）：
  - `instances(id, name, dir_name UNIQUE, mc_version, loader, loader_version, optifine, version_id, group_name, favorite, icon, settings JSON, install_state, created_at, last_played, play_time_secs)`
  - `content(id, instance_id→instances ON DELETE CASCADE, kind, file_name, enabled, source, project_id, version_id, version_number, title, sha1, sha512, size, client_side, server_side, dependency_of, installed_at, UNIQUE(instance_id,kind,file_name))`
  - `content_history`（v2，被替换文件的备份路径，用于回退）
  - `accounts(id, kind, username, uuid, xuid, expires_at, active, created_at)`——令牌在系统凭据管理器（服务名 `CubeLaunch`，键 `account:<id>:refresh` / `account:<id>:mc`，长值分块为 `#0..#n`）
  - `settings(key, value)`（`global` 键为 GlobalSettings JSON，未知字段向前兼容）
  - `jobs`（任务持久化，用于重试与重启恢复）、`servers`、`play_sessions`
- 实例目录：`instances/<目录名>/minecraft`；备份：`instances/<目录名>/backups`（存档 zip、`loader-change__*.zip`、`content/` 旧版本模组）；整合包手动下载清单：`instances/<目录名>/import-manual.json`。
- 共享缓存：`shared/versions`、`shared/libraries`、`shared/assets`（含 `log_configs`、`virtual/legacy`）、`shared/runtimes/<component>`（`.complete` 标记）。
- 临时与元数据缓存：`cache/meta`、`cache/tmp`、`cache/installers`、`cache/imports`。
- 日志：`logs/launcher.<日期>.log`（脱敏，保留 7 个）。

## 9. 已运行的验证与结果
- `cargo test --lib`：97 通过，0 失败，2 忽略（需真实网络 / 系统凭据存储）。覆盖：实例路径隔离与同版本多实例、复制/删除影响范围、版本元数据解析与规则（含 versionRange、default-user-jvm）、继承合并、启动参数（中文/空格路径、内存、旧版参数、快速加入服务器）、Java 选择与内存校验、加载器版本映射、依赖解析（固定版本、可选依赖、循环、冲突、无兼容版本、仅服务端）、jar 内版本谓词（Fabric 与 Maven 范围）、下载（校验、哈希不匹配、断点续传、服务器不支持续传、重试与回退、取消、暂停/继续、缓存复用）、任务（去重、失败重试、重启恢复）、安全解压、存档备份恢复、整合包校验、内容启用/禁用/卸载/回退、数据库迁移、设置持久化、脱敏、离线 UUID。
- `pnpm check`：tsc、eslint（0 错误 0 警告）、vitest（4 个）通过。
- 性能（release 构建，本机，数据目录含 5 个实例）：窗口出现 93 ms（首次 450 ms）；首页渲染出真实数据 ≤ 0.77 s（含轮询误差）；空闲时 cubelaunch.exe 私有内存约 19 MB（工作集约 48 MB），WebView2 共 7 个进程私有内存约 195 MB；cubelaunch.exe 14.6 MB；NSIS 安装包见第 12 节最新大小。
- 真实端到端：见第 4 节“已实现且实测”。
- 截图检查（通过 WebView2 远程调试驱动真实窗口）：主页、实例库、实例详情（概览/模组/光影/Java 与内存/完整性检查）、发现（真实 Modrinth 搜索与详情）、下载任务、账户、设置、新建实例对话框；深色与浅色主题；900×600 最小窗口。截图在 `.dev-data/shots/`（不提交）。界面检查中发现并修复：页签栏多余滚动条、搜索框被挤压、下载记录前导“·”、光影运行环境误判（slug/ID 不一致）。
- 未覆盖：见第 4 节“已实现未实测”。

## 10. 已知问题
- 在真实 Modrinth 数据中，依赖未固定版本时解析器先选最新稳定版，再由 jar 元数据检查纠正；纠正需要下载候选文件，网络慢时安装会变慢。（`content/install.rs::verify_declared_constraints`）
- Forge 加载器版本列表来自约 5000 条的 maven-metadata.xml，慢网下首次查询需数秒（有 30 分钟缓存）。
- 用 CLI 安装内容时可传入 slug；解析器现会统一转为项目 ID。若旧数据里 `content.project_id` 是 slug，光影运行环境检测会失效（开发数据已修正）。
- 游戏中途被外部（任务管理器）结束时退出码非 0，会显示崩溃对话框；启动器内“停止”已区分为非崩溃（`launch/mod.rs`）。
- clippy 仍有 9 条风格建议（sort_by_key、复杂类型等），不影响功能。
- NSIS 安装包（6.8 MB）未签名，Windows SmartScreen 可能提示“未知发布者”。GitHub Actions 工作流已添加但尚未在 GitHub 上运行过。
- 界面尚无全局键盘快捷键说明页（已支持 Ctrl+1…6 切换页面、焦点样式、ARIA 角色）。

## 11. 平台与外部限制
- 登录：Microsoft 要求每个第三方启动器自行注册应用并经 Mojang 审核；CubeLaunch 不内置任何应用 ID 或密钥。
- 加载器：Forge 安装器注释要求“不要自动化下载”，界面在选择 Forge 时提示支持其开发者；Quilt 不支持。NeoForge 1.20.1 构建来自 `net.neoforged:forge`。
- OptiFine：不支持 Fabric/NeoForge；Forge 下需用户确认 OptiFine 下载页注明的 Forge 兼容版本。
- 内容平台：Modrinth 无需 Key；CurseForge 需 Key，作者禁止第三方下载的文件只能手动下载。
- Java 分发：仅使用 Mojang 官方 Java 运行时清单（逐文件 SHA-1 校验）；该清单没有覆盖的平台需用户自行安装 Java。
- 跨平台：Windows 实测；macOS/Linux 仅理论支持（Linux 凭据存储依赖 Secret Service）。

## 12. 代码状态
- 仓库：git@github.com:HarryNotF0und/CubeLaunch.git，分支 `main`（按用户要求直接在 main 开发）。
- 起点提交 `6c43b0b Initial commit`（仅 LICENSE）为已有内容；其后所有提交均为本轮开发。
- 本地 git 身份（仅本仓库）：HarryNotFound / sio2harry@gmail.com。
- 未推送到远程（推送需用户确认）。
- `.dev-data/`（测试数据、截图）已在 .gitignore 中。

## 13. 接手建议
先读：本文件 → `src-tauri/src/lib.rs` → `install.rs` → `launch/mod.rs` → `content/install.rs` → `src/lib/api.ts` → `src/App.tsx`。

最值得立即做的事：
1. 拿到已批准的 Azure 应用 ID，实测 Microsoft 登录与正版启动（`auth.rs`）。
2. 在干净的 Windows 虚拟机上验证 NSIS 安装（含 `/S` 静默安装）、卸载与升级（数据目录保留），并确认 GitHub Actions 构建通过。
3. 加入 tauri-plugin-updater 与签名流程，并为安装包签名。
4. 用 1.12.2 Forge / 1.7.10 实测旧版安装与 natives 路径。
5. 补全英文翻译，并为 Discover/安装计划写组件测试。

## 14. 不应误删的用户数据与注意事项
- 绝不删除 `instances/*/minecraft/saves` 与 `instances/*/backups`。删除实例前界面会展示影响范围；删除只作用于 `instances/<目录名>`（`instance::ensure_inside` 保护）。
- 缓存清理只删除未被任何实例引用的版本与库；任一实例的版本信息无法解析时拒绝清理（`commands_content::referenced`）。
- 数据库迁移只能追加（`db.rs` 的 MIGRATIONS 数组末尾新增），不得修改已发布的迁移。
- 更换加载器前自动备份 mods/config/options.txt；内容更新会把旧文件移入 `backups/content` 并记录在 `content_history`，可回退。
- 系统凭据管理器中的 `CubeLaunch` 条目是用户登录凭据，不要在测试中清空。
