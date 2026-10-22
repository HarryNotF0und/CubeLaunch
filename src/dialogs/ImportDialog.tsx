import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { FileArchive, FolderSearch } from "lucide-react";
import { api, type Candidate, type PackSummary } from "../lib/api";
import { useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { loaderName } from "../lib/format";
import { Button, Dialog, Empty, Notice, Spinner } from "../components/ui";

const launcherName: Record<string, string> = { official: "官方启动器", prism: "Prism Launcher", multimc: "MultiMC", hmcl: "HMCL / 版本隔离" };

export function ImportDialog({ open, onOpenChange, initialPath }: { open: boolean; onOpenChange: (o: boolean) => void; initialPath?: string }) {
  const [tab, setTab] = useState<"file" | "launcher">("file");
  return (
    <Dialog open={open} onOpenChange={onOpenChange} wide title="导入" description="导入整合包、CubeLaunch 实例备份，或从其他启动器迁移实例。">
      <div className="tabs-list">
        <button className="tab" data-state={tab === "file" ? "active" : "inactive"} onClick={() => setTab("file")}>文件（整合包 / 实例）</button>
        <button className="tab" data-state={tab === "launcher" ? "active" : "inactive"} onClick={() => setTab("launcher")}>其他启动器</button>
      </div>
      {tab === "file" ? <FileImport initialPath={initialPath} onDone={() => onOpenChange(false)} /> : <LauncherImport onDone={() => onOpenChange(false)} />}
    </Dialog>
  );
}

export function FileImport({ initialPath, onDone }: { initialPath?: string; onDone: () => void }) {
  const [path, setPath] = useState(initialPath ?? "");
  const [kind, setKind] = useState<"modpack" | "instance" | null>(null);
  const [summary, setSummary] = useState<PackSummary | null>(null);
  const [name, setName] = useState("");
  const { busy, run } = useAction();
  const qc = useQueryClient();
  const navigate = useApp((s) => s.navigate);

  async function inspect(p: string) {
    setPath(p);
    setSummary(null);
    const k = await run(() => api.classifyFile(p));
    if (k === "instance") {
      setKind("instance");
    } else if (k === "modpack") {
      setKind("modpack");
      const s = await run(() => api.inspectModpack(p));
      if (s) {
        setSummary(s);
        setName(s.version ? `${s.name} ${s.version}` : s.name);
      }
    } else if (k) {
      useApp.getState().toast({ kind: "warning", title: "这个文件是单个模组/资源包，请在实例详情页或直接拖入启动器安装到指定实例" });
    }
  }

  async function pick() {
    const p = await openDialog({ multiple: false, filters: [{ name: "整合包或实例", extensions: ["mrpack", "zip"] }] });
    if (typeof p === "string") await inspect(p);
  }

  useEffect(() => {
    if (initialPath) void inspect(initialPath);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialPath]);

  async function doImport() {
    const inst = await run(() => (kind === "instance" ? api.importInstance(path, name || null) : api.importModpack(path, name || null)), { success: "已开始导入，可在下载任务中查看进度" });
    if (inst) {
      qc.invalidateQueries({ queryKey: ["instances"] });
      onDone();
      navigate({ page: "instance", instanceId: inst.id });
    }
  }

  return (
    <div className="col" style={{ gap: 12 }}>
      <div className="row">
        <input className="input grow" value={path} readOnly placeholder="选择 .mrpack、CurseForge 整合包 .zip 或 CubeLaunch 实例 .zip" />
        <Button onClick={pick}><FileArchive size={15} /> 选择文件</Button>
      </div>
      {busy && <Spinner label="正在读取文件" />}
      {summary && (
        <div className="panel panel-pad col">
          <div className="row"><strong className="grow">{summary.name}</strong><span className="badge">{summary.format === "mrpack" ? "Modrinth" : "CurseForge"}</span></div>
          <div className="small subtle">Minecraft {summary.mcVersion} · {loaderName[summary.loader] ?? summary.loader} {summary.loaderVersion ?? ""} · {summary.fileCount} 个文件{summary.hasOverrides ? " · 含覆盖文件" : ""}</div>
          {summary.warnings.map((w) => <Notice key={w} kind="warn">{w}</Notice>)}
        </div>
      )}
      {kind === "instance" && <Notice kind="info">这是 CubeLaunch 导出的实例，将恢复其文件和设置，并补全游戏文件。</Notice>}
      {kind && (
        <div className="field" style={{ marginBottom: 0 }}>
          <label>新实例名称（可选）</label>
          <input className="input" value={name} onChange={(e) => setName(e.target.value)} />
        </div>
      )}
      <div className="row" style={{ justifyContent: "flex-end" }}>
        <Button variant="primary" busy={busy} disabledReason={!kind ? "请先选择文件" : null} onClick={doImport}>导入为新实例</Button>
      </div>
    </div>
  );
}

function LauncherImport({ onDone }: { onDone: () => void }) {
  const [list, setList] = useState<Candidate[] | null>(null);
  const [saves, setSaves] = useState(true);
  const { busy, run } = useAction();
  const qc = useQueryClient();
  async function scan(extra: string | null) {
    const r = await run(() => api.scanLaunchers(extra));
    if (r) setList(r);
  }
  async function pickDir() {
    const p = await openDialog({ directory: true, multiple: false, title: "选择 .minecraft 或 Prism/MultiMC 数据目录" });
    if (typeof p === "string") await scan(p);
  }
  async function importOne(c: Candidate) {
    const r = await run(() => api.importLauncherInstance(c, { name: c.name, includeSaves: saves, includeScreenshots: false, includeLogs: false }), {
      success: `已导入 ${c.name}，正在复用本地游戏文件并补全缺失部分`,
    });
    if (r) {
      qc.invalidateQueries({ queryKey: ["instances"] });
      onDone();
    }
  }
  return (
    <div className="col" style={{ gap: 12 }}>
      <div className="row">
        <Button variant="primary" busy={busy} onClick={() => scan(null)}><FolderSearch size={15} /> 扫描常见位置</Button>
        <Button onClick={pickDir}>选择目录…</Button>
        <span className="grow" />
        <label className="check small"><input type="checkbox" checked={saves} onChange={(e) => setSaves(e.target.checked)} /> 复制存档</label>
      </div>
      <p className="hint">只读取源目录，不会修改或删除其他启动器的文件。导入时复制模组、配置、资源包等到新的独立实例；源目录里已有的游戏本体、依赖库和资源文件校验无误后直接复用，不会重新下载。</p>
      {list === null ? null : list.length === 0 ? (
        <Empty title="没有找到可导入的实例">可以手动选择 .minecraft 目录或 Prism/MultiMC 的数据目录。</Empty>
      ) : (
        <div className="list" style={{ maxHeight: 320, overflow: "auto" }}>
          {list.map((c, i) => (
            <div key={i} className="list-row">
              <div className="grow" style={{ minWidth: 0 }}>
                <div className="row"><strong className="ellipsis">{c.name}</strong><span className="badge">{launcherName[c.launcher] ?? c.launcher}</span></div>
                <div className="small muted ellipsis selectable">{c.mcVersion ?? "未知版本"} · {loaderName[c.loader] ?? c.loader} {c.loaderVersion ?? ""} · {c.mods} 个模组 · {c.saves} 个存档 · {c.gameDir}</div>
                {c.problem && <div className="small" style={{ color: "var(--warning)" }}>{c.problem}</div>}
              </div>
              <Button size="sm" disabledReason={c.problem && !c.mcVersion ? c.problem : c.loader === "quilt" ? "不支持 Quilt" : null} onClick={() => importOne(c)}>导入</Button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
