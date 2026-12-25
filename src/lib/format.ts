export function formatBytes(n: number | null | undefined): string {
  if (n == null || !isFinite(n)) return "—";
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}

export function formatSpeed(bps: number): string {
  return `${formatBytes(bps)}/s`;
}

export function formatDuration(secs: number | null | undefined): string {
  if (secs == null) return "—";
  if (secs < 60) return `${Math.round(secs)} 秒`;
  if (secs < 3600) return `${Math.floor(secs / 60)} 分 ${Math.round(secs % 60)} 秒`;
  const h = Math.floor(secs / 3600);
  return `${h} 小时 ${Math.floor((secs % 3600) / 60)} 分`;
}

export function formatPlayTime(secs: number): string {
  if (secs === 0) return "0 分钟";
  if (secs < 60) return "不到 1 分钟";
  if (secs < 3600) return `${Math.floor(secs / 60)} 分钟`;
  return `${(secs / 3600).toFixed(secs < 36000 ? 1 : 0)} 小时`;
}

export function formatCount(n: number): string {
  if (n >= 1e8) return `${(n / 1e8).toFixed(1)} 亿`;
  if (n >= 1e4) return `${(n / 1e4).toFixed(n >= 1e5 ? 0 : 1)} 万`;
  return String(n);
}

export function relativeTime(unixSecs: number | null | undefined): string {
  if (!unixSecs) return "从未";
  const d = Date.now() / 1000 - unixSecs;
  if (d < 60) return "刚刚";
  if (d < 3600) return `${Math.floor(d / 60)} 分钟前`;
  if (d < 86400) return `${Math.floor(d / 3600)} 小时前`;
  if (d < 86400 * 30) return `${Math.floor(d / 86400)} 天前`;
  return new Date(unixSecs * 1000).toLocaleDateString("zh-CN");
}

export function isoDate(s: string): string {
  const d = new Date(s);
  return isNaN(d.getTime()) ? s : d.toLocaleDateString("zh-CN");
}

export const loaderName: Record<string, string> = {
  vanilla: "原版",
  fabric: "Fabric",
  forge: "Forge",
  neoforge: "NeoForge",
  quilt: "Quilt",
};

export const kindName: Record<string, string> = {
  mod: "模组",
  shader: "光影包",
  resourcepack: "资源包",
  modpack: "整合包",
};
