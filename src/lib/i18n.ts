// Lightweight gettext-style i18n: Simplified Chinese source strings are the keys,
// other languages provide translations; missing entries fall back to Chinese.
import { useSyncExternalStore } from "react";

type Dict = Record<string, string>;

const en: Dict = {
  主页: "Home",
  实例库: "Instances",
  发现内容: "Discover",
  下载任务: "Downloads",
  账户: "Accounts",
  设置: "Settings",
  启动: "Play",
  启动游戏: "Play",
  停止: "Stop",
  新建实例: "New instance",
  导入: "Import",
  搜索: "Search",
  取消: "Cancel",
  确定: "OK",
  保存: "Save",
  删除: "Delete",
  复制: "Duplicate",
  重命名: "Rename",
  打开文件夹: "Open folder",
  模组: "Mods",
  光影包: "Shader packs",
  资源包: "Resource packs",
  整合包: "Modpacks",
  存档: "Worlds",
  日志: "Logs",
  截图: "Screenshots",
  概览: "Overview",
  "Java 与内存": "Java & memory",
  正在运行: "Running",
  未安装: "Not installed",
  安装中: "Installing",
  已就绪: "Ready",
  已损坏: "Broken",
  最近游玩: "Recently played",
  暂无实例: "No instances yet",
};

const dicts: Record<string, Dict> = { "zh-CN": {}, en };
let lang = "zh-CN";
const listeners = new Set<() => void>();

export function setLanguage(l: string) {
  lang = dicts[l] ? l : "zh-CN";
  document.documentElement.lang = lang;
  listeners.forEach((f) => f());
}

export function t(s: string, vars?: Record<string, string | number>): string {
  let out = dicts[lang]?.[s] ?? s;
  if (vars) for (const [k, v] of Object.entries(vars)) out = out.replaceAll(`{${k}}`, String(v));
  return out;
}

export function useLanguage(): string {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => lang,
  );
}

export const languages = [
  { id: "zh-CN", label: "简体中文" },
  { id: "en", label: "English（部分）" },
];
