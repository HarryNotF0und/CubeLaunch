// Typed wrappers around Tauri commands. Types mirror the Rust structs (camelCase).
import { invoke } from "@tauri-apps/api/core";

export interface AppError {
  code: string;
  message: string;
  detail?: string | null;
}

export function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "message" in e && "code" in e;
}

export function errorMessage(e: unknown): string {
  if (isAppError(e)) return e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(cmd, args);
}

// ---------------------------------------------------------------- types
export interface MemorySettings { maxMb: number; minMb?: number | null }
export interface WindowSettings { width?: number | null; height?: number | null; fullscreen: boolean }
export interface DownloadSettings { concurrency: number; speedLimitKbps: number; retries: number; mirror: string }
export interface ProxySettings { mode: string; url: string }
export interface GlobalSettings {
  language: string;
  theme: "system" | "light" | "dark";
  javaPath?: string | null;
  memory: MemorySettings;
  autoMemory: boolean;
  jvmArgs: string;
  gameArgs: string;
  window: WindowSettings;
  launcherVisibility: "keep" | "minimize" | "hide";
  restoreOnExit: boolean;
  download: DownloadSettings;
  proxy: ProxySettings;
  msaClientId: string;
  backupBeforeLaunch: boolean;
  maxBackups: number;
  instanceView: "grid" | "list";
  showSnapshots: boolean;
  selectedInstance?: string | null;
}
export interface InstanceSettings {
  javaPath?: string | null;
  memory?: MemorySettings | null;
  jvmArgs?: string | null;
  gameArgs?: string | null;
  window?: WindowSettings | null;
  launcherVisibility?: string | null;
  backupBeforeLaunch?: boolean | null;
  joinServer?: string | null;
}
export type Loader = "vanilla" | "fabric" | "forge" | "neoforge";
export interface Instance {
  id: string;
  name: string;
  dirName: string;
  mcVersion: string;
  loader: Loader;
  loaderVersion?: string | null;
  optifine?: string | null;
  versionId?: string | null;
  group?: string | null;
  favorite: boolean;
  icon?: string | null;
  settings: InstanceSettings;
  installState: "pending" | "installing" | "ready" | "broken";
  createdAt: number;
  lastPlayed?: number | null;
  playTimeSecs: number;
}
export interface SystemInfo {
  appVersion: string; os: string; osVersion: string; arch: string;
  totalMemoryMb: number; availableMemoryMb: number; dataDir: string; dbSchema: number;
}
export interface VersionEntry { id: string; kind: string; releaseTime: string; installed: boolean }
export interface VersionList { latestRelease: string; latestSnapshot: string; versions: VersionEntry[] }
export interface LoaderVersion { version: string; stable: boolean; recommended: boolean; experimental: boolean }
export type JobState = "queued" | "downloading" | "installing" | "paused" | "done" | "failed" | "cancelled";
export interface Job {
  id: string; kind: string; title: string; instanceId?: string | null; state: JobState; phase: string;
  totalBytes: number; doneBytes: number; totalFiles: number; doneFiles: number; speed: number;
  etaSecs?: number | null; error?: AppError | null; createdAt: number; updatedAt: number;
}
export interface JavaInstall { path: string; home: string; version: string; major: number; arch: string; vendor?: string | null; source: string }
export interface JavaRequirement { requiredMajor: number; maxMajor?: number | null; component?: string | null; reason: string }
export interface MemoryInfo { totalMb: number; availableMb: number; recommendedMb: number; maxSafeMb: number }
export interface Account { id: string; kind: "msa" | "offline"; username: string; uuid: string; xuid?: string | null; expiresAt?: number | null; active: boolean; createdAt: number }
export interface DeviceCode { deviceCode: string; userCode: string; verificationUri: string; expiresIn: number; interval: number; message: string }
export interface PreflightReport {
  ok: boolean; java?: JavaInstall | null; javaRequirement?: JavaRequirement | null; maxMb: number; minMb?: number | null;
  warnings: string[]; problems: [string, string][]; commandPreview?: string[] | null;
}
export interface RunningGame { instanceId: string; pid: number; startedAt: number }
export interface LogLine { level: string; text: string }
export interface Finding { id: string; title: string; suggestion: string; evidence: string; confidence: string }
export interface ExitInfo { instanceId: string; code?: number | null; crashed: boolean; crashReport?: string | null; findings: Finding[]; durationSecs: number }
export interface LogFile { relPath: string; sizeBytes: number; modified: number }
export interface World { name: string; sizeBytes: number; lastModified: number }
export interface Backup { fileName: string; world: string; sizeBytes: number; createdAt: number }
export interface Server { id: number; instanceId?: string | null; name: string; address: string }
export interface Screenshot { name: string; path: string; sizeBytes: number; modified: number }
export interface DeletePreview { path: string; sizeBytes: number; saves: number; mods: number; screenshots: number; backups: number }
export interface CopyOptions { name: string; includeSaves: boolean; includeScreenshots: boolean; includeLogs: boolean }
export type ContentKind = "mod" | "shader" | "resourcepack" | "modpack";
export interface SearchQuery {
  query: string; kind: ContentKind; gameVersion?: string | null; loader?: string | null; categories: string[];
  sort: string; offset: number; limit: number;
}
export interface SearchHit {
  source: string; id: string; slug: string; title: string; description: string; author: string; iconUrl?: string | null;
  downloads: number; follows: number; categories: string[]; gameVersions: string[]; dateModified: string;
  clientSide: string; serverSide: string; kind: string;
}
export interface SearchResult { hits: SearchHit[]; total: number; offset: number; limit: number }
export interface Project {
  source: string; id: string; slug: string; title: string; description: string; body: string; bodyFormat: string;
  author: string; iconUrl?: string | null; downloads: number; follows: number; categories: string[]; loaders: string[];
  gameVersions: string[]; clientSide: string; serverSide: string; kind: string; license?: string | null; updated: string;
  pageUrl: string; links: { label: string; url: string }[]; gallery: string[];
}
export interface ContentFile { url?: string | null; fileName: string; size: number; primary: boolean; sha1?: string | null; sha512?: string | null }
export interface Dependency { projectId?: string | null; versionId?: string | null; kind: string; fileName?: string | null }
export interface ContentVersion {
  source: string; id: string; projectId: string; name: string; versionNumber: string; gameVersions: string[]; loaders: string[];
  versionType: string; datePublished: string; downloads: number; files: ContentFile[]; dependencies: Dependency[]; changelog?: string | null;
}
export interface PlanItem { projectId: string; title: string; version: ContentVersion; kind: string; reason: string; replaces?: string | null; clientSide: string }
export interface InstallPlan {
  items: PlanItem[]; optional: { projectId: string; title: string; requiredBy: string; installed: boolean }[];
  conflicts: string[]; unresolved: string[]; warnings: string[]; satisfied: string[];
}
export interface Installed {
  id: number; instanceId: string; kind: string; fileName: string; enabled: boolean; source: string;
  projectId?: string | null; versionId?: string | null; versionNumber?: string | null; title?: string | null;
  sha1?: string | null; sha512?: string | null; size?: number | null; clientSide?: string | null;
  dependencyOf?: string | null; installedAt: number; isDir: boolean;
}
export interface UpdateInfo { contentId: number; title: string; kind: string; current?: string | null; latest: string; versionId: string; projectId: string; versionType: string }
export interface HistoryEntry { id: number; projectId: string; fileName: string; versionNumber?: string | null; replacedAt: number }
export interface ShaderRuntime { installed?: string | null; shaderLoaders: string[]; suggestion?: [string, string] | null; note: string }
export interface ManualFile { title: string; fileName: string; folder: string; pageUrl: string }
export interface IntegrityReport {
  filesOk: boolean; filesMessage?: string | null; missingDependencies: string[]; duplicateMods: string[];
  wrongLoader: string[]; declaredConflicts: string[]; manualDownloads: ManualFile[];
}
export interface PackSummary {
  format: string; name: string; version: string; mcVersion: string; loader: string; loaderVersion?: string | null;
  fileCount: number; skippedServerOnly: number; hasOverrides: boolean; warnings: string[];
}
export interface Candidate {
  launcher: string; name: string; gameDir: string; mcVersion?: string | null; loader: string; loaderVersion?: string | null;
  mods: number; saves: number; sizeBytes: number; problem?: string | null;
}
export interface OptiFineInfo { mcVersion: string; edition: string; hasPatcher: boolean; launchwrapper?: string | null }
export interface CacheStats {
  librariesBytes: number; assetsBytes: number; versionsBytes: number; runtimesBytes: number; tempBytes: number; instancesBytes: number;
  unreferencedVersions: string[]; unreferencedLibraries: number; unreferencedBytes: number;
}
export interface SourceStatus { modrinth: boolean; curseforge: boolean; curseforgeMessage?: string | null }

// ---------------------------------------------------------------- commands
export const api = {
  systemInfo: () => call<SystemInfo>("system_info"),
  getSettings: () => call<GlobalSettings>("get_settings"),
  saveSettings: (settings: GlobalSettings) => call<GlobalSettings>("save_settings", { settings }),
  resetSettings: () => call<GlobalSettings>("reset_settings"),

  listVersions: (force = false) => call<VersionList>("list_versions", { force }),
  loaderVersions: (loader: string, mc: string) => call<LoaderVersion[]>("loader_versions", { loader, mc }),

  listInstances: () => call<Instance[]>("list_instances"),
  getInstance: (id: string) => call<Instance>("get_instance", { id }),
  createInstance: (data: { name: string; mcVersion: string; loader: Loader; loaderVersion?: string | null; group?: string | null; icon?: string | null }) =>
    call<Instance>("create_instance", { data }),
  updateInstance: (id: string, patch: Partial<{ name: string; group: string; favorite: boolean; icon: string; settings: InstanceSettings }>) =>
    call<Instance>("update_instance", { id, patch }),
  setInstanceIcon: (id: string, path: string | null) => call<Instance>("set_instance_icon", { id, path }),
  instanceIconData: (id: string) => call<string | null>("instance_icon_data", { id }),
  copyInstance: (id: string, options: CopyOptions) => call<Instance>("copy_instance", { id, options }),
  deletePreview: (id: string) => call<DeletePreview>("delete_preview", { id }),
  deleteInstance: (id: string) => call<void>("delete_instance", { id }),
  instancePath: (id: string, sub?: string) => call<string>("instance_path", { id, sub: sub ?? null }),
  repairInstance: (id: string) => call<string>("repair_instance", { id }),
  changeLoader: (id: string, loader: Loader, loaderVersion: string | null) => call<string>("change_loader", { id, loader, loaderVersion }),

  listJobs: () => call<Job[]>("list_jobs"),
  jobAction: (id: string, action: "pause" | "resume" | "cancel" | "retry" | "remove") => call<string | null>("job_action", { id, action }),
  clearJobs: () => call<void>("clear_jobs"),

  listJava: (refresh = false) => call<JavaInstall[]>("list_java", { refresh }),
  probeJava: (path: string) => call<JavaInstall>("probe_java", { path }),
  installJava: (major: number) => call<string>("install_java", { major }),
  memoryInfo: (instanceId?: string) => call<MemoryInfo>("memory_info", { instanceId: instanceId ?? null }),
  memoryWarnings: (maxMb: number, minMb?: number | null) => call<string[]>("memory_warnings", { maxMb, minMb: minMb ?? null }),

  listAccounts: () => call<Account[]>("list_accounts"),
  addOfflineAccount: (name: string) => call<Account>("add_offline_account", { name }),
  setActiveAccount: (id: string) => call<void>("set_active_account", { id }),
  removeAccount: (id: string) => call<void>("remove_account", { id }),
  refreshAccount: (id: string) => call<Account>("refresh_account", { id }),
  msaLoginStart: () => call<DeviceCode>("msa_login_start"),
  msaLoginCancel: () => call<void>("msa_login_cancel"),

  preflight: (id: string) => call<PreflightReport>("preflight", { id }),
  launch: (id: string) => call<RunningGame>("launch_instance", { id }),
  killGame: (id: string) => call<void>("kill_game", { id }),
  runningGames: () => call<RunningGame[]>("running_games"),
  gameLogs: (id: string) => call<LogLine[]>("game_logs", { id }),
  listLogFiles: (id: string) => call<LogFile[]>("list_log_files", { id }),
  readLogFile: (id: string, relPath: string) => call<string>("read_log_file", { id, relPath }),
  analyzeLog: (text: string) => call<Finding[]>("analyze_log", { text }),
  exportDiagnostics: (id: string, dest: string) => call<string>("export_diagnostics", { id, dest }),

  listWorlds: (id: string) => call<World[]>("list_worlds", { id }),
  listBackups: (id: string) => call<Backup[]>("list_backups", { id }),
  backupWorld: (id: string, world: string) => call<Backup>("backup_world", { id, world }),
  restoreBackup: (id: string, file: string) => call<void>("restore_backup", { id, file }),
  deleteBackup: (id: string, file: string) => call<void>("delete_backup", { id, file }),

  listServers: () => call<Server[]>("list_servers"),
  addServer: (name: string, address: string, instanceId?: string | null) => call<void>("add_server", { name, address, instanceId: instanceId ?? null }),
  removeServer: (id: number) => call<void>("remove_server", { id }),

  listScreenshots: (id: string) => call<Screenshot[]>("list_screenshots", { id }),
  deleteScreenshot: (id: string, name: string) => call<void>("delete_screenshot", { id, name }),

  contentSources: () => call<SourceStatus>("content_sources"),
  setCurseforgeKey: (key: string | null) => call<void>("set_curseforge_key", { key }),
  contentSearch: (source: string, query: SearchQuery) => call<SearchResult>("content_search", { source, query }),
  contentProject: (source: string, id: string) => call<Project>("content_project", { source, id }),
  contentCategories: () => call<[string, string][]>("content_categories"),
  contentVersions: (source: string, projectId: string, kind: string, instanceId: string | null, all: boolean) =>
    call<ContentVersion[]>("content_versions", { source, projectId, kind, instanceId, all }),
  planInstall: (source: string, instanceId: string, projectId: string, versionId: string | null, kind: string) =>
    call<InstallPlan>("plan_install", { source, instanceId, projectId, versionId, kind }),
  installContent: (source: string, instanceId: string, items: { projectId: string; versionId: string; kind: string; title: string; reason: string; clientSide?: string | null }[]) =>
    call<string>("install_content", { source, instanceId, items }),
  listContent: (instanceId: string, kind: string) => call<Installed[]>("list_content", { instanceId, kind }),
  setContentEnabled: (instanceId: string, ids: number[], enabled: boolean) => call<void>("set_content_enabled", { instanceId, ids, enabled }),
  removeContent: (instanceId: string, ids: number[]) => call<void>("remove_content", { instanceId, ids }),
  identifyContent: (instanceId: string) => call<number>("identify_content", { instanceId }),
  checkUpdates: (instanceId: string) => call<UpdateInfo[]>("check_updates", { instanceId }),
  contentHistory: (instanceId: string, projectId: string) => call<HistoryEntry[]>("content_history", { instanceId, projectId }),
  rollbackContent: (instanceId: string, historyId: number) => call<void>("rollback_content", { instanceId, historyId }),
  shaderRuntime: (instanceId: string) => call<ShaderRuntime>("shader_runtime", { instanceId }),
  checkIntegrity: (instanceId: string) => call<IntegrityReport>("check_integrity", { instanceId }),
  fixDependencies: (instanceId: string) => call<string | null>("fix_dependencies", { instanceId }),
  importFiles: (instanceId: string, kind: string, paths: string[]) => call<number>("import_files", { instanceId, kind, paths }),
  classifyFile: (path: string) => call<string>("classify_file", { path }),

  inspectModpack: (path: string) => call<PackSummary>("inspect_modpack", { path }),
  importModpack: (path: string, name: string | null) => call<Instance>("import_modpack", { path, name }),
  installModrinthModpack: (versionId: string, name: string | null) => call<Instance>("install_modrinth_modpack", { versionId, name }),
  exportMrpack: (instanceId: string, dest: string, options: { name: string; version: string; summary?: string | null; include: string[] }) =>
    call<number>("export_mrpack", { instanceId, dest, options }),
  exportInstance: (instanceId: string, dest: string, options: CopyOptions) => call<void>("export_instance", { instanceId, dest, options }),
  importInstance: (path: string, name: string | null) => call<Instance>("import_instance", { path, name }),
  scanLaunchers: (extra: string | null) => call<Candidate[]>("scan_launchers", { extra }),
  importLauncherInstance: (candidate: Candidate, options: CopyOptions) => call<Instance>("import_launcher_instance", { candidate, options }),

  inspectOptifine: (path: string) => call<OptiFineInfo>("inspect_optifine", { path }),
  installOptifine: (instanceId: string, path: string) => call<string>("install_optifine", { instanceId, path }),
  uninstallOptifine: (instanceId: string) => call<void>("uninstall_optifine", { instanceId }),

  cacheStats: () => call<CacheStats>("cache_stats"),
  cleanCache: (unreferenced: boolean) => call<number>("clean_cache", { unreferenced }),
};
