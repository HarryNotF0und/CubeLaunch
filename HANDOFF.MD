# CubeLaunch 交接文档（HANDOFF.MD）

> 最后更新：2026-10-22（第二轮审查：任务系统暂停/槽位/轮询修复、更换加载器失败状态、前端订阅与分包；详见第 16 节）。新的 agent 只读本文件即可接手。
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
- **启动与后台文件操作互斥**：`AppState::begin_launch` / `begin_instance_operation` 返回 RAII guard，进入预检前占用实例；失败、取消 future 或操作返回时释放。复制、删除、导入本地文件、更换加载器的后台文件操作也占用该实例。更换加载器必须通过 `InstanceGuard::handoff` 原子地把占用移交给已入队的安装任务，避免任务刚开始便把自身判为 busy。
- **内容扫描**：schema v3 的 `content_fingerprints` 保存文件大小与纳秒修改时间；未变文件不重复计算哈希、不写 DB。变化时重算 SHA-1，只有内容确实改变才清除线上项目/版本身份。文件名匹配使用 HashMap/HashSet，扫描写入一个事务，哈希计算在 DB 锁外完成。升级后首次扫描会计算哈希建立指纹。
- **HTTP 连接复用**：保存选中实例、主题等非网络设置不重配下载引擎；只有代理变化才重建 reqwest 客户端，只有实际切换镜像模式才清空镜像冷却状态。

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
- `cubelaunch.db`（schema v3）：
  - `instances(id, name, dir_name UNIQUE, mc_version, loader, loader_version, optifine, version_id, group_name, favorite, icon, settings JSON, install_state, created_at, last_played, play_time_secs)`
  - `content(id, instance_id→instances ON DELETE CASCADE, kind, file_name, enabled, source, project_id, version_id, version_number, title, sha1, sha512, size, client_side, server_side, dependency_of, installed_at, UNIQUE(instance_id,kind,file_name))`
  - `content_history`（v2，被替换文件的备份路径，用于回退）
  - `content_fingerprints(content_id→content ON DELETE CASCADE, size, modified_ns)`（v3，扫描缓存；修改时间以十进制纳秒字符串保存，不改变前端 Installed 类型）
  - `accounts(id, kind, username, uuid, xuid, expires_at, active, created_at)`——令牌在系统凭据管理器（服务名 `CubeLaunch`，键 `account:<id>:refresh` / `account:<id>:mc`，长值分块为 `#0..#n`）
  - `settings(key, value)`（`global` 键为 GlobalSettings JSON，未知字段向前兼容）
  - `jobs`（任务持久化，用于重试与重启恢复）、`servers`、`play_sessions`
- 实例目录：`instances/<目录名>/minecraft`；备份：`instances/<目录名>/backups`（存档 zip、`loader-change__*.zip`、`content/` 旧版本模组）；整合包手动下载清单：`instances/<目录名>/import-manual.json`。
- 共享缓存：`shared/versions`、`shared/libraries`、`shared/assets`（含 `log_configs`、`virtual/legacy`）、`shared/runtimes/<component>`（`.complete` 标记）。
- 临时与元数据缓存：`cache/meta`、`cache/tmp`、`cache/installers`、`cache/imports`。
- 日志：`logs/launcher.<日期>.log`（脱敏，保留 7 个）。

## 9. 已运行的验证与结果
- `cargo test --lib`：本轮新增回归测试，最终数量与结果见第 15 节。原有覆盖：实例路径隔离与同版本多实例、复制/删除影响范围、版本元数据解析与规则（含 versionRange、default-user-jvm）、继承合并、启动参数（中文/空格路径、内存、旧版参数、快速加入服务器）、Java 选择与内存校验、加载器版本映射、依赖解析（固定版本、可选依赖、循环、冲突、无兼容版本、仅服务端）、jar 内版本谓词（Fabric 与 Maven 范围）、下载（校验、哈希不匹配、断点续传、服务器不支持续传、重试与回退、取消、暂停/继续、缓存复用）、任务（去重、失败重试、重启恢复）、安全解压、存档备份恢复、整合包校验、内容启用/禁用/卸载/回退、数据库迁移、设置持久化、脱敏、离线 UUID。
- `pnpm check`：tsc、eslint（0 错误 0 警告）、vitest（4 个）通过。最新 `cargo test --lib` 结果见第 16 节。
- 性能（前轮 release 构建的历史基线，本机，数据目录含 5 个实例；本轮未重新测量这些指标）：窗口出现 93 ms（首次 450 ms）；首页渲染出真实数据 ≤ 0.77 s（含轮询误差）；空闲时 cubelaunch.exe 私有内存约 19 MB（工作集约 48 MB），WebView2 共 7 个进程私有内存约 195 MB；cubelaunch.exe 14.6 MB。
- 真实端到端：见第 4 节“已实现且实测”。
- 截图检查（通过 WebView2 远程调试驱动真实窗口）：主页、实例库、实例详情（概览/模组/光影/Java 与内存/完整性检查）、发现（真实 Modrinth 搜索与详情）、下载任务、账户、设置、新建实例对话框；深色与浅色主题；900×600 最小窗口。截图在 `.dev-data/shots/`（不提交）。界面检查中发现并修复：页签栏多余滚动条、搜索框被挤压、下载记录前导“·”、光影运行环境误判（slug/ID 不一致）。
- 未覆盖：见第 4 节“已实现未实测”。

## 10. 已知问题
- 在真实 Modrinth 数据中，依赖未固定版本时解析器先选最新稳定版，再由 jar 元数据检查纠正；纠正需要下载候选文件，网络慢时安装会变慢。（`content/install.rs::verify_declared_constraints`）
- Forge 加载器版本列表来自约 5000 条的 maven-metadata.xml，慢网下首次查询需数秒（有 30 分钟缓存）。
- 用 CLI 安装内容时可传入 slug；解析器现会统一转为项目 ID。若旧数据里 `content.project_id` 是 slug，光影运行环境检测会失效（开发数据已修正）。
- 游戏中途被外部（任务管理器）结束时退出码非 0，会显示崩溃对话框；启动器内“停止”已区分为非崩溃（`launch/mod.rs`）。
- clippy 仍有 9 条风格建议（sort_by_key、复杂类型等），不影响功能。
- NSIS 安装包未签名，Windows SmartScreen 可能提示“未知发布者”。推送 main 会触发 GitHub Actions 构建；远程 CI 结果以对应运行记录为准，不把本地打包成功等同于远程 CI 已通过。
- 界面尚无全局键盘快捷键说明页（已支持 Ctrl+1…6 切换页面、焦点样式、ARIA 角色）。
- 依赖解析不是完整的版本约束求解器：同一项目若已经选定版本，随后遇到不同的固定版本要求，会明确报告冲突，不会静默忽略；jar 检查不会为了满足固定版本而擅自替换该依赖，也不会放行新产生的缺失依赖。
- 文件扫描以大小和修改时间为变化提示，无法发现刻意同时保留大小与修改时间的修改；指纹缓存不是内容安全校验的替代品。首次扫描旧数据、复制/导入后的新实例会重新计算内容哈希。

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
- 审查基线为 `59a989c`；本轮用户已明确授权修复、优化、更新交接文档并推送到 `origin/main`。后续推送仍以当次用户授权为准。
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

## 15. 2026-10-22 代码审查修复与性能优化

### 修复内容
- 内容回退备份改为“时间戳 + UUID + 文件名”，通过不覆盖已有目标的硬链接归档；不支持硬链接时使用 `create_new` 复制。快速重复归档同名文件不再覆盖旧备份，旧命名备份仍可回退。
- 原版资源包、光影包不再进入模组加载器校验，避免下载完成后报 `no_loader`。
- 启动预检前先占用实例，阻止主页多个启动按钮并发创建同一实例的 Java 进程；失败释放占用。后台文件操作与启动使用同一占用机制。
- 依赖计划只把已启用内容当成可用前置；安装前不再过滤新模组的 `missing` 违规。“修复依赖”入口同样排除禁用项，检查固定版本，并拒绝含冲突或未解析项的计划。
- 已安装依赖若不符合固定 `version_id`，会生成替换项；传递依赖的固定版本冲突明确报告；仅含 `version_id` 的依赖也会解析所属项目。jar 约束回退不允许静默改变平台声明的固定依赖。
- 同名文件被外部替换后，更新 SHA-1/大小并清除过期的线上身份与版本；单纯修改时间变化、内容哈希未变时保留身份。
- 限速等待可被暂停、取消打断；取消/暂停不再向全局限速器留下大额未来欠额。取消已暂停的下载也会清理 `.part`；控制通道关闭时不会陷入空转。

### 性能与线程规则
- 内容扫描的文件名匹配从 O(n²) 改为 O(n)，排序缓存比较键；数据库同步批量提交。未变文件的后续扫描不重算哈希、不做数据库写入。
- 内容列表扫描、实例复制/删除/删除预览、更换加载器时的压缩备份、本地文件导入均改为异步 Tauri 命令，并通过 `AppState::blocking` 执行文件工作；前端 invoke 接口不变。
- 启动前存档备份与 natives 解压放入 `spawn_blocking`，避免阻塞 Tokio 工作线程。
- 非网络设置保存不重建 HTTP 连接池，下载选项变化也复用客户端，只有代理变化才重建。回归测试使用本机 keep-alive HTTP 服务验证保存设置、调整并发后三次请求只建立一次 TCP 连接。

### 验证与边界
- 本轮测试全部使用独立临时目录、本机 HTTP 测试服务与构造元数据；未修改实际实例、存档或系统凭据，也未重新下载游戏/整合包。
- `cargo test --lib`：117 通过、0 失败、2 忽略（比审查基线新增 20 个回归测试）。新增覆盖：原版资源包/光影包完整安装步骤、禁用前置与缺失依赖拦截、固定版本替换与传递冲突、固定依赖不被 jar 回退擅改、同名备份多次回退、同大小文件替换后身份失效、旧记录首次建立指纹、未变扫描零数据库写入、v2→v3 保留内容并级联清理指纹、并发启动占用与失败释放、后台操作到任务的占用交接、HTTP keep-alive 复用、低限速暂停/取消/恢复、暂停后取消清理与控制通道关闭。默认忽略的两个测试仍需真实外网或系统凭据环境。
- `pnpm check` 与 `pnpm build` 已通过；`cargo clippy --lib --tests` 已通过，仍有原有风格提示；Rust 文件执行了 `cargo fmt`。
- Windows release 编译成功（本次约 15 分 59 秒，`lto=true` / `codegen-units=1` 会分别优化库与可执行文件，耗时较长）。首次打包因沙箱网络禁止下载 NSIS 工具而失败，随后复用已编译产物运行 `pnpm tauri bundle --bundles nsis`，下载并校验打包工具后成功生成安装包。
- 本轮产物：`src-tauri/target/release/cubelaunch.exe`（15,455,232 字节），`src-tauri/target/release/bundle/nsis/CubeLaunch_0.1.0_x64-setup.exe`（7,145,909 字节，6.81 MiB）。未提交构建产物到 Git，也未重新执行安装卸载实测。
- 若以后只有打包工具下载失败，不必重新全量编译：使用 `pnpm tauri bundle --bundles nsis --no-binary-patching` 复用已成功编译且已写入 bundle 类型的 exe。此次未加最后一个参数，重复 patch 提示找不到原 marker，但 NSIS 成功生成；自动更新仍未启用。
- 不把单元测试等同于真实游戏验证：本轮没有重跑前文的原版/Fabric/Forge/NeoForge 启动、正版登录或安装器安装卸载流程，也没有给出优化后的启动耗时/内存/吞吐量数值。

## 16. 2026-10-22 第二轮审查（任务系统、加载器更换、前端渲染）

审查范围：第 15 节未覆盖的 `jobs.rs`、安装/更换加载器路径、OptiFine 安装路径、前端状态订阅与打包。

### 修复的 bug
- **暂停丢失并导致任务重复运行**（`jobs.rs`）：`make_job` 创建暂停通道时丢弃了接收端，tokio `watch::Sender::send` 在没有接收端时不会更新值。因此在任务协程订阅之前暂停（例如刚排队就暂停），只改变了显示状态，任务照常运行；随后点“继续”会误判为“重启恢复的任务”，再启动一份相同任务。现改用 `send_replace`，暂停值总会被保存。
- **排队中暂停的任务占用任务槽**：原先先获取槽位再等待取消暂停，几个暂停的排队任务即可阻塞全部任务（最多 3 个并行）。现在先等待取消暂停再取槽；取到槽后若已被暂停则归还。新增 `started` 标记，未开始的任务继续后显示“等待中”而非“下载中”。
- **暂停状态被覆盖**：任务在两个步骤之间被暂停时，`JobCtx::download` / `installing` 会把状态改回下载中/安装中，界面显示 0 速度且没有“继续”按钮。现在暂停期间保留“已暂停”状态（阶段文字仍更新）。
- **空闲时持续推送任务快照**：存在暂停（包括重启后恢复为暂停）或排队任务时，进度推送每 400 ms 发送全部任务快照，并触发前端整页重渲染。现在只有下载中/安装中的任务需要周期推送，暂停/排队仅在状态变化时推送。
- **更换加载器失败后以错误的加载器启动**（`commands::change_loader` → `install::install_instance`）：数据库先写入新加载器，若安装失败或被取消，旧 `version_id` 仍在，实例被标为 `ready`，界面显示新加载器但实际启动旧版本（模组静默不加载）。现在更换时同时清空 `version_id` 并设为 `pending`（新增 `instance::set_version_state`）；排队失败时恢复原加载器、原状态与原 `version_id`。安装失败后实例显示“修复/安装”。
- **OptiFine 独立安装同类问题**（`commands_content::install_optifine`）：原版实例写入 OptiFine 后若安装任务失败，会以原版启动却显示 OptiFine。现同样先清空 `version_id`。

### 性能
- 前端：`App`、`Toasts`、`CrashDialog` 与各页面原先用无选择器的 `useApp()` 订阅整个 store，下载期间每 400 ms 的任务推送会重渲染整个应用。现改为窄选择器 / `useShallow`；`LaunchButton` 只订阅本实例活动任务的标题，`InstanceDetail` 只订阅本实例的任务与运行状态，主页只订阅活动任务（无活动任务时列表浅比较相等，不重渲染）。
- 前端分包：`InstanceDetail`、`Discover`、`Downloads`、`Accounts`、`Settings` 改为 `React.lazy` 懒加载（`Suspense` 显示加载指示）。启动主包从 572.6 kB（gzip 174.9 kB）降为 487.9 kB（gzip 152.4 kB），Vite 的 500 kB 告警消失。`isActiveJob` 放在 `src/lib/store.ts`。

### 验证
- `cargo test --lib`：119 通过、0 失败、2 忽略（后续补充修复后为 121，见本节末尾）。新增：`paused_queued_job_does_not_hold_a_slot`（同时覆盖“排队即暂停再继续”不会重复运行）、`idle_paused_jobs_do_not_trigger_periodic_emits`。
- `pnpm check`（tsc、eslint、vitest 4 个）通过；`vite build` 无分包告警；`cargo clippy --lib --tests` 无错误，风格提示数量不变；已 `cargo fmt`。
- 真实界面冒烟（`pnpm tauri dev` + CDP，开发数据目录，无网络下载）：依次进入实例库、发现、下载任务、账户、设置、主页和实例详情，懒加载页面均正常渲染。
- 未做：本轮未重跑游戏启动、安装包安装/卸载与性能数值测量；更换加载器失败路径只有代码与状态推理，未在真实安装失败下实测（新增的 `set_version_state` 为简单 SQL 更新）。

### 后续补充修复（同日，用户要求处理审查遗留项）
- **运行中任务暂停时释放任务槽**：任务槽许可（`OwnedSemaphorePermit`）保存在 `Job.permit`。暂停已开始的任务时释放许可，其他任务可立即使用；继续时先显示“等待中”，由 `reacquire_and_unpause` 重新取得空闲槽位后才解除暂停，因此始终不超过 `MAX_PARALLEL_JOBS`。等待槽位期间再次暂停或取消会归还刚取得的许可；`resuming` 标记防止重复点击继续产生多个等待协程。残留边界：任务在两个下载步骤之间的非下载工作（如读取 jar）不检查暂停，若此时被暂停，会在无槽位的情况下把这段工作做完，然后在下一次下载处等待。
- **删除实例时清理日志缓冲**：`launch::clear_logs` 在 `delete_instance` 成功后移除该实例的内存日志（每实例最多 5000 行）。
- **CSP 允许 MCIM 图片**：`img-src` 增加 `https://mod.mcimirror.top`，镜像若返回自身域名的图标/图库地址也能显示。是否会出现这种地址尚未实测（测试时 MCIM 返回 503）。
- 新增测试：`paused_running_job_frees_its_slot_and_resume_waits_for_one`（暂停释放槽位、继续时排队等待、最终全部槽位归还）、`clear_logs_drops_the_buffer`。`cargo test --lib` 现为 121 通过、0 失败、2 忽略；`pnpm check`、`cargo clippy --lib --tests` 无错误。

## 17. 2026-10-22 点击“安装”崩溃修复与全页面 UI 检查

### 崩溃根因与修复
- **现象**：点击“安装/修复/创建并安装”等会排队任务的按钮后界面卡住，随后整个程序退出。
- **根因**：Tauri 的同步命令（`#[tauri::command] fn`）在主线程执行，主线程没有 Tokio 运行时上下文；`jobs.rs` 中提交任务时调用 `tokio::spawn`，触发 `there is no reactor running` panic。release 配置 `panic = "abort"`，因此直接崩溃（开发版日志可见 `panic in a function that cannot unwind`）。
- **修复**：新增 `src-tauri/src/rt.rs::spawn`：当前线程有运行时则用 `tokio::spawn`，否则用 `tauri::async_runtime::spawn`。`jobs.rs` 的三处 spawn 与 `msa_login_start` 都改用它。另把会排队任务或做磁盘/网络 I/O 的同步命令改为 `#[tauri::command(async)]`（create_instance、repair_instance、job_action、install_java、install_content、import_modpack、rollback_content、日志/存档/备份/截图列表等），不再阻塞 UI 线程。新增测试 `spawns_from_a_thread_without_a_runtime`。
- **实测**：开发版真实界面“新建实例 → 创建并安装”完成（3961/3961 文件），日志无 panic。

### UI 修复（暗色、浅色、900×600 小窗口逐页检查）
- 开关（Switch）：原生按钮内边距导致圆点溢出轨道；新增禁用样式。
- 启动参数文本框宽度占满；内容列表（模组/光影/资源包）高度随条目数变化，不再出现大块空白。
- “从未”统一为“从未游玩”；主页与实例详情改为“上次游玩 X / 从未游玩”。
- 实例卡片状态行固定高度，各卡片按钮对齐。
- 分段按钮选中态更明显（强调色背景、边框、加粗）。
- 发现页：目标为原版实例且浏览模组时，不再显示红色加载错误；改为不过滤版本列表、显示“原版实例无法加载模组”提示，安装按钮禁用并说明原因，隐藏“显示不兼容版本”。
- 版本选择：搜索结果中完全匹配的版本排第一（搜 1.21.1 不再先列出 1.21.11 / 1.21.10）。
- 检查过的页面：主页、实例库（网格/列表）、实例详情全部标签、发现（详情/版本/安装计划弹窗）、下载任务、账户与离线账户弹窗、设置全部分区，以及重命名/复制/导出/删除/导入（两个标签）弹窗。

### 其他
- 适配 rustc 1.99 新增的 clippy 规则（`sort_by_key`、文档缩进、`as_chunks`、复杂类型别名等）；`cargo clippy --all-targets -- -D warnings` 现在零警告。
- 验证：`cargo test --lib` 122 通过、0 失败、2 忽略；`pnpm check` 通过；`cargo fmt --check` 通过。
- 测试遗留：开发数据目录（`.dev-data/测试 数据`）中的“UI 安装测试”“UI 安装测试 2”未能删除：各实例的 `minecraft` 目录被外部进程占用（关闭 CubeLaunch 后仍无法重命名，ACL 正常，疑似本机安全软件），应用正确提示“无法删除实例目录，可能有文件正被其他程序占用”。重启后可再删除；不影响代码。
- 未做：本轮没有重跑游戏启动、正版登录与安装包安装/卸载。

## 18. 2026-10-22 从其他启动器导入时复用本地游戏文件

- **问题**：“导入 → 其他启动器”只复制模组、配置、存档等，随后的安装任务把游戏本体、依赖库、资源文件（数百 MB）全部重新下载，即使源 `.minecraft` 里已经有了。
- **实现**（`src-tauri/src/reuse.rs`）：
  - `roots_for(game_dir)`：从导入的游戏目录向上找含 `libraries/` 或 `assets/` 的目录，覆盖官方启动器 `.minecraft`、HMCL 版本隔离 `.minecraft/versions/<id>`、Prism/MultiMC 数据目录。
  - `fill(files, shared, roots)`：对共享库中缺失的文件，在源目录找同路径文件；客户端 jar 另外查找 Prism 的 `libraries/com/mojang/minecraft/<mc>/minecraft-<mc>-client.jar` 与 HMCL 以版本名命名的 jar。**只有大小与哈希都匹配才复用**，经 `.part` 临时文件硬链接（失败则复制）后原子改名；没有哈希的文件不复用。多线程校验。
  - 安装任务参数 `InstallParams.local_roots`（随任务持久化，默认空）。`import_launcher_instance` 用 `commands::submit_install_reusing` 提交。安装流程在版本 JSON、资源索引、全部计划文件（含 Forge 安装器依赖）下载前先复用；元数据未给哈希的库（如 Fabric loader / intermediary）会先取 Maven 旁的 `.sha1`（约 40 字节）确认后再复用。
  - Forge/NeoForge：导入时先复用处理器的已声明输出；若所有带哈希的输出均已就位且加载器版本 JSON 的库全部存在，则跳过整个处理器链（否则无输出声明的步骤会重新下载 Mojang 映射表，约 8 MB）。修复（repair）流程不受影响，仍按原逻辑逐个检查。
- **仍需联网的部分**：官方版本清单、Fabric 元数据/配置 JSON（KB 级）；Forge/NeoForge 安装器 jar（数 MB，其他启动器通常不保留）；源目录缺少或校验不通过的文件。Java 沿用已有检测（含官方启动器自带运行时）。
- **验证**：`cubelaunch-cli import <dir>`（新增子命令）在空数据目录导入一个用硬链接构造的 HMCL 风格 `.minecraft`（Forge 1.20.1 与 Fabric 1.21.1 隔离版本，Forge 安装器缓存预先放入）：Forge 复用 3703/3758 个文件，耗时由 40 s 降为 9 s；Fabric 复用其余缺失文件；新共享库中非硬链接文件只有两个加载器版本 JSON（约 19 KB），两实例均为 ready，`args` 预检无问题，存档已复制。新增单测 2 个，`cargo test --lib` 124 通过；clippy（all-targets）、fmt、`pnpm check` 通过。未在真实 HMCL/Prism/官方启动器目录上实测（本机 `.minecraft` 没有游戏文件），也未在界面中点击导入（用户正在运行已安装版 CubeLaunch，单实例限制使开发版无法同时启动）。
