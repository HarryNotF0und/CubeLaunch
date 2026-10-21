# CubeLaunch

一个快速、轻量、实例隔离可靠的 Minecraft Java 版启动器。基于 Tauri 2 + React + TypeScript + Rust。

- 游戏版本与实例分离：同一版本可创建多个完全独立的实例（mods / config / saves / resourcepacks / shaderpacks / screenshots / logs / options.txt 各自独立），游戏本体、依赖库、资源文件、Java 在实例间共享且只下载一次。
- 加载器：Fabric、Forge、NeoForge（官方元数据查询版本 + 官方安装器流程），OptiFine（用户从官网下载后选择文件安装）。
- 内容：Modrinth（搜索 / 详情 / 依赖解析 / 安装 / 更新 / 回退），CurseForge（需自备 API Key）。安装前检查模组 jar 内声明的依赖版本范围。
- 整合包：.mrpack 导入导出、CurseForge 整合包导入、CubeLaunch 实例导入导出、从官方启动器 / Prism / MultiMC / HMCL 迁移。
- 下载引擎：并发上限、断点续传、哈希校验后原子替换、暂停 / 继续 / 取消 / 重试、重启后可恢复、限速、代理、中国大陆镜像（BMCLAPI + MCIM，失败自动回退官方源，文件按元数据哈希校验）。
- Java：自动检测、按版本元数据与加载器规则选择、下载 Mojang 官方 Java 运行时；内存推荐与校验。
- 账户：Microsoft 设备码登录（Xbox / XSTS / Minecraft 所有权检查，令牌存系统凭据管理器）与离线账户。
- 实时日志、崩溃证据分析、脱敏诊断包导出、存档备份恢复、服务器收藏、截图查看、缓存统计与安全清理。

> 平台：Windows 10/11 已实际验证；macOS / Linux 在架构上支持（路径、规则、Java 布局、凭据存储均已处理），但**未经实测**。

## 环境准备

| 工具 | 版本（开发时实测） |
| --- | --- |
| Rust | 1.99（stable, MSVC 工具链） |
| Node.js | 22 |
| pnpm | 10 |
| Windows | Visual Studio C++ 生成工具、WebView2（Win10/11 自带） |

Linux 还需 Tauri 的系统依赖（webkit2gtk-4.1、libsecret 等），见 https://tauri.app/start/prerequisites/ 。

## 开发运行

```bash
pnpm install
```

```bash
pnpm tauri dev
```

开发时建议使用独立数据目录，避免影响正式数据：

```bash
CUBELAUNCH_HOME=./.dev-data pnpm tauri dev
```

## 检查与测试

```bash
pnpm check
```

（= `tsc --noEmit` + `eslint src` + `vitest run`）

```bash
cd src-tauri && cargo test --lib
```

需要真实网络或系统凭据存储的测试默认忽略，可手动运行：

```bash
cd src-tauri && cargo test --lib -- --ignored
```

### 开发者 CLI

`src-tauri/src/bin/cubelaunch-cli.rs` 直接调用与界面相同的核心代码，用于端到端验证（创建实例、安装、安装模组、打印启动参数、真实启动游戏）：

```bash
cd src-tauri && cargo run --features cli --bin cubelaunch-cli -- list
```

## 构建打包

```bash
pnpm tauri build
```

产物：`src-tauri/target/release/bundle/nsis/CubeLaunch_<版本>_x64-setup.exe`，以及绿色版可执行文件 `src-tauri/target/release/cubelaunch.exe`。在可执行文件旁放一个空的 `portable.txt` 即进入便携模式（数据存放在 `./data`）。

### Windows 安装包

- 按当前用户安装（默认 `%LOCALAPPDATA%\Programs\CubeLaunch`），**不需要管理员权限**，没有 UAC 弹窗。
- 内置 WebView2 引导程序：系统缺少 WebView2 时自动安装（需联网）。
- 创建开始菜单快捷方式，安装完成后可直接启动。
- 支持静默安装：`CubeLaunch_<版本>_x64-setup.exe /S`（可加 `/D=安装目录`，必须放在最后）。
- 卸载不会删除游戏数据（`%APPDATA%\CubeLaunch` 中的实例、存档等）。

推送到 `main` 或推送 `v*` 标签时，GitHub Actions（`.github/workflows/build-windows.yml`）会在 GitHub 服务器上自动构建安装包：普通推送作为构建产物（Artifacts）上传，标签会附加到草稿 Release。

安装包**未签名**；自动更新架构未启用（需要配置更新源与签名密钥）。

## 外部配置

| 用途 | 配置方式 |
| --- | --- |
| Microsoft 正版登录 | 设置 → 账户与内容平台 → 填写 Azure 应用（客户端）ID。在 Azure 门户注册应用：账户类型选择“个人 Microsoft 账户”，开启“允许公共客户端流”；新应用需通过 https://aka.ms/mce-reviewappid 申请 Minecraft API 权限。不需要也不使用客户端密钥。 |
| CurseForge | 设置中填写 API Key（保存到系统凭据管理器），或设置环境变量 `CUBELAUNCH_CURSEFORGE_API_KEY`。Key 在 https://console.curseforge.com/ 申请。 |
| 数据目录 | 环境变量 `CUBELAUNCH_HOME`；默认 Windows `%APPDATA%\CubeLaunch`，macOS `~/Library/Application Support/CubeLaunch`，Linux `~/.local/share/CubeLaunch` |
| 日志级别 | 环境变量 `CUBELAUNCH_LOG`（如 `debug`） |

## 数据目录结构

```text
<数据目录>/
  cubelaunch.db              SQLite：实例、已安装内容、账户元数据（不含令牌）、设置、任务
  instances/<名称>/minecraft 实例游戏目录（完全隔离）
  instances/<名称>/backups   存档备份、加载器更换前的配置备份、被替换的模组旧版本
  shared/versions|libraries|assets|runtimes   共享只读缓存
  cache/                     元数据缓存、临时下载、安装器
  logs/                      启动器日志（已脱敏，保留 7 天）
```

## 常见问题

- **正版登录提示“未配置应用 ID”/“应用未获批准”**：见上方外部配置；这是 Microsoft / Mojang 的要求，启动器不内置他人的应用 ID。
- **下载很慢 / 无法连接**：设置 → 下载与网络 → 下载源选择“中国大陆镜像”。游戏版本信息与文件、Fabric / Forge / NeoForge、Java 运行时经 BMCLAPI，Modrinth 经 MCIM；两者为社区维护的第三方镜像，失败时自动改用官方源，并暂停使用该镜像 10 分钟。Microsoft 登录与 CurseForge 始终直连官方。
- **提示需要 Java 8 / 17 / 21 / 25**：启动器会按版本自动选择；没有合适的 Java 时，“修复”会自动下载 Mojang 官方运行时。
- **安装模组提示“没有兼容版本”**：该项目没有声明支持该实例的游戏版本 / 加载器，启动器不会自动装入不兼容的版本。
- **OptiFine 为什么不能自动下载**：OptiFine 只在官网分发（带广告的下载页，无公开 API），需手动下载后在实例概览中选择文件。
- **Fabric 模组提示依赖版本不满足**：安装时会读取模组 jar 中声明的依赖范围并自动选择满足要求的前置版本；无法满足时会取消安装并说明原因，不会写入实例。

## 许可证

MIT
