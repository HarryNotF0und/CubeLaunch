import { useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openPath } from "@tauri-apps/plugin-opener";
import { ArrowUpCircle, FileSearch, FolderOpen, History, Plus, Trash2, Upload } from "lucide-react";
import { api, type Installed, type Instance, type UpdateInfo } from "../../lib/api";
import { useAction } from "../../lib/hooks";
import { useApp } from "../../lib/store";
import { useShallow } from "zustand/react/shallow";
import { formatBytes, kindName, relativeTime } from "../../lib/format";
import { Button, Confirm, Dialog, Empty, ErrorState, Notice, SearchInput, Spinner, Switch } from "../../components/ui";
import { InstallPlanDialog } from "../../dialogs/InstallPlan";

const folder: Record<string, string> = { mod: "mods", shader: "shaderpacks", resourcepack: "resourcepacks" };

export function ContentTab({ inst, kind }: { inst: Instance; kind: "mod" | "shader" | "resourcepack" }) {
  const q = useQuery({ queryKey: ["content", inst.id, kind], queryFn: () => api.listContent(inst.id, kind) });
  const runtime = useQuery({ queryKey: ["content", "shader-runtime", inst.id], queryFn: () => api.shaderRuntime(inst.id), enabled: kind === "shader", retry: false });
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<"all" | "on" | "off">("all");
  const [selected, setSelected] = useState<number[]>([]);
  const [removing, setRemoving] = useState<number[] | null>(null);
  const [updates, setUpdates] = useState<UpdateInfo[] | null>(null);
  const [history, setHistory] = useState<Installed | null>(null);
  const [planFor, setPlanFor] = useState<{ projectId: string; title: string } | null>(null);
  const { run, busy } = useAction();
  const qc = useQueryClient();
  const { navigate, setTargetInstance } = useApp(useShallow((s) => ({ navigate: s.navigate, setTargetInstance: s.setTargetInstance })));
  const running = useApp((s) => s.running[inst.id]);
  const parent = useRef<HTMLDivElement>(null);

  const list = useMemo(() => {
    const s = search.trim().toLowerCase();
    return (q.data ?? []).filter(
      (r) => (!s || (r.title ?? "").toLowerCase().includes(s) || r.fileName.toLowerCase().includes(s)) && (filter === "all" || (filter === "on") === r.enabled),
    );
  }, [q.data, search, filter]);
  const virt = useVirtualizer({ count: list.length, getScrollElement: () => parent.current, estimateSize: () => 56, overscan: 10 });
  const refresh = () => qc.invalidateQueries({ queryKey: ["content", inst.id] });
  const lockReason = running ? "游戏运行中，无法修改文件" : null;

  async function toggle(ids: number[], enabled: boolean) {
    await run(() => api.setContentEnabled(inst.id, ids, enabled));
    refresh();
  }
  async function importLocal() {
    const exts = kind === "mod" ? ["jar"] : ["zip"];
    const p = await openDialog({ multiple: true, filters: [{ name: kindName[kind], extensions: exts }] });
    const paths = Array.isArray(p) ? p : typeof p === "string" ? [p] : [];
    if (paths.length) {
      await run(() => api.importFiles(inst.id, kind, paths), { success: `已添加 ${paths.length} 个文件` });
      refresh();
    }
  }

  return (
    <div>
      {kind === "shader" && runtime.data && (
        <div style={{ marginBottom: 12 }}>
          {runtime.data.installed ? (
            <Notice kind="success" title="光影运行环境已就绪">{runtime.data.note}</Notice>
          ) : (
            <Notice kind="warn" title="缺少光影运行环境">
              {runtime.data.note}
              {runtime.data.suggestion && (
                <div style={{ marginTop: 6 }}>
                  <Button size="sm" disabledReason={lockReason} onClick={() => setPlanFor({ projectId: runtime.data!.suggestion![0], title: runtime.data!.suggestion![1] })}>安装 {runtime.data.suggestion[1]}</Button>
                </div>
              )}
            </Notice>
          )}
        </div>
      )}
      <div className="row" style={{ marginBottom: 12 }}>
        <SearchInput value={search} onChange={setSearch} placeholder={`搜索已安装的${kindName[kind]}`} />
        <select className="select" value={filter} onChange={(e) => setFilter(e.target.value as "all")} aria-label="状态筛选">
          <option value="all">全部</option><option value="on">已启用</option><option value="off">已禁用</option>
        </select>
        <Button onClick={() => run(async () => openPath(await api.instancePath(inst.id, folder[kind])))} icon title="打开文件夹" aria-label="打开文件夹"><FolderOpen size={15} /></Button>
        <Button onClick={importLocal} disabledReason={lockReason}><Upload size={15} /> 添加文件</Button>
        <Button busy={busy} onClick={async () => { const u = await run(() => api.checkUpdates(inst.id)); if (u) setUpdates(u.filter((x) => x.kind === kind)); }}><ArrowUpCircle size={15} /> 检查更新</Button>
        <Button variant="primary" onClick={() => { setTargetInstance(inst.id); navigate({ page: "discover" }); }}><Plus size={15} /> 浏览{kindName[kind]}</Button>
      </div>
      {selected.length > 0 && (
        <div className="row panel panel-pad" style={{ marginBottom: 8, padding: "6px 12px" }}>
          <span className="grow small">已选择 {selected.length} 项</span>
          <Button size="sm" disabledReason={lockReason} onClick={() => toggle(selected, true)}>启用</Button>
          <Button size="sm" disabledReason={lockReason} onClick={() => toggle(selected, false)}>禁用</Button>
          <Button size="sm" variant="danger" disabledReason={lockReason} onClick={() => setRemoving(selected)}>删除</Button>
          <Button size="sm" variant="ghost" onClick={() => setSelected([])}>取消选择</Button>
        </div>
      )}
      {q.isLoading ? (
        <Spinner />
      ) : q.error ? (
        <ErrorState error={q.error} onRetry={() => q.refetch()} />
      ) : (q.data ?? []).length === 0 ? (
        <div className="panel">
          <Empty title={`还没有${kindName[kind]}`} action={<Button variant="primary" onClick={() => { setTargetInstance(inst.id); navigate({ page: "discover" }); }}>浏览{kindName[kind]}</Button>}>
            可以在“发现内容”中搜索安装，或把文件拖入窗口。
          </Empty>
        </div>
      ) : (
        <>
          {(q.data ?? []).some((r) => r.source === "local") && (
            <div className="row small subtle" style={{ marginBottom: 8 }}>
              <span className="grow">部分文件为手动添加，尚未识别来源。</span>
              <Button size="sm" variant="ghost" busy={busy} onClick={async () => { const n = await run(() => api.identifyContent(inst.id)); if (n !== undefined) { useApp.getState().toast({ kind: "info", title: n ? `通过 Modrinth 哈希识别了 ${n} 个文件` : "没有找到完全匹配的文件" }); refresh(); } }}>
                <FileSearch size={14} /> 用哈希识别
              </Button>
            </div>
          )}
          <div ref={parent} className="list" style={{ height: Math.max(list.length, 1) * 56 + 2, maxHeight: "calc(100vh - 330px)", minHeight: 58, overflow: "auto" }}>
            {list.length === 0 ? <div className="empty small">没有匹配的项目</div> : (
              <div style={{ height: virt.getTotalSize(), position: "relative" }}>
                {virt.getVirtualItems().map((v) => {
                  const r = list[v.index];
                  const sel = selected.includes(r.id);
                  return (
                    <div key={r.id} className={`list-row ${sel ? "selected" : ""}`} style={{ position: "absolute", top: 0, left: 0, right: 0, transform: `translateY(${v.start}px)`, height: v.size }}>
                      <input type="checkbox" checked={sel} aria-label="选择" onChange={(e) => setSelected((s) => (e.target.checked ? [...s, r.id] : s.filter((x) => x !== r.id)))} style={{ accentColor: "var(--accent)" }} />
                      <div className="grow" style={{ minWidth: 0, opacity: r.enabled ? 1 : 0.55 }}>
                        <div className="row">
                          <span className="ellipsis">{r.title ?? r.fileName}</span>
                          {r.versionNumber && <span className="small muted ellipsis">{r.versionNumber}</span>}
                          {r.source === "local" ? <span className="badge">本地文件</span> : <span className="badge info">{r.source === "modrinth" ? "Modrinth" : "CurseForge"}</span>}
                          {r.dependencyOf && <span className="badge">{r.dependencyOf} 的前置</span>}
                        </div>
                        <div className="small muted ellipsis">{r.fileName}{r.size ? ` · ${formatBytes(r.size)}` : ""}{r.isDir ? " · 文件夹" : ""}</div>
                      </div>
                      {r.projectId && <Button size="sm" variant="ghost" icon title="历史版本" aria-label="历史版本" onClick={() => setHistory(r)}><History size={14} /></Button>}
                      <Switch checked={r.enabled} disabled={!!running} label={r.enabled ? "禁用" : "启用"} onChange={(v) => toggle([r.id], v)} />
                      <Button size="sm" variant="ghost" icon aria-label="删除" disabledReason={lockReason} onClick={() => setRemoving([r.id])}><Trash2 size={14} /></Button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
          <p className="hint" style={{ marginTop: 6 }}>共 {q.data?.length} 项，已启用 {q.data?.filter((x) => x.enabled).length} 项。禁用会把文件重命名为 .disabled，不会删除。</p>
        </>
      )}
      <Confirm open={!!removing} onOpenChange={(o) => !o && setRemoving(null)} danger title={`删除 ${removing?.length ?? 0} 项${kindName[kind]}？`} confirmLabel="删除" busy={busy}
        onConfirm={async () => { await run(() => api.removeContent(inst.id, removing!)); setRemoving(null); setSelected([]); refresh(); }}>
        <p className="subtle">文件将从实例的 {folder[kind]} 文件夹中删除。</p>
      </Confirm>
      {updates && <UpdatesDialog inst={inst} updates={updates} onClose={() => setUpdates(null)} />}
      {history && <HistoryDialog inst={inst} item={history} onClose={() => { setHistory(null); refresh(); }} />}
      {planFor && <InstallPlanDialog source="modrinth" inst={inst} projectId={planFor.projectId} versionId={null} kind="mod" title={planFor.title} onClose={() => { setPlanFor(null); runtime.refetch(); }} />}
    </div>
  );
}

function UpdatesDialog({ inst, updates, onClose }: { inst: Instance; updates: UpdateInfo[]; onClose: () => void }) {
  const [sel, setSel] = useState<string[]>(updates.filter((u) => u.versionType === "release").map((u) => u.projectId));
  const { run, busy } = useAction();
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} wide title="可用更新" description="仅检查从 Modrinth 安装或已识别的内容，并按实例的版本与加载器筛选。"
      footer={<><Button onClick={onClose}>关闭</Button>{updates.length > 0 && <Button variant="primary" busy={busy} disabledReason={sel.length === 0 ? "请选择要更新的项目" : null} onClick={async () => {
        const items = updates.filter((u) => sel.includes(u.projectId)).map((u) => ({ projectId: u.projectId, versionId: u.versionId, kind: u.kind, title: u.title, reason: "requested" }));
        const ok = await run(() => api.installContent("modrinth", inst.id, items), { success: "已开始更新，旧版本会保留以便回退" });
        if (ok) onClose();
      }}>更新所选（{sel.length}）</Button>}</>}>
      {updates.length === 0 ? <Empty title="全部是最新版本" /> : (
        <div className="list">
          {updates.map((u) => (
            <label key={u.projectId} className="list-row" style={{ cursor: "pointer" }}>
              <input type="checkbox" checked={sel.includes(u.projectId)} onChange={(e) => setSel((s) => (e.target.checked ? [...s, u.projectId] : s.filter((x) => x !== u.projectId)))} />
              <div className="grow"><div>{u.title}</div><div className="small muted">{u.current ?? "未知"} → {u.latest}</div></div>
              {u.versionType !== "release" && <span className="badge warn">{u.versionType === "beta" ? "测试版" : "早期版本"}</span>}
            </label>
          ))}
        </div>
      )}
    </Dialog>
  );
}

function HistoryDialog({ inst, item, onClose }: { inst: Instance; item: Installed; onClose: () => void }) {
  const h = useQuery({ queryKey: ["history", inst.id, item.projectId], queryFn: () => api.contentHistory(inst.id, item.projectId!) });
  const { run, busy } = useAction();
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`${item.title ?? item.fileName} 的历史版本`} description={`当前：${item.versionNumber ?? item.fileName}`}>
      {h.isLoading ? <Spinner /> : (h.data ?? []).length === 0 ? <Empty title="没有可回退的版本">更新或替换后，旧版本会保存在这里。</Empty> : (
        <div className="list">
          {h.data!.map((e) => (
            <div key={e.id} className="list-row">
              <div className="grow"><div>{e.versionNumber ?? e.fileName}</div><div className="small muted">{e.fileName} · 替换于 {relativeTime(e.replacedAt)}</div></div>
              <Button size="sm" busy={busy} onClick={async () => { const ok = await run(async () => { await api.rollbackContent(inst.id, e.id); return true; }, { success: "已回退" }); if (ok) onClose(); }}>回退到此版本</Button>
            </div>
          ))}
        </div>
      )}
    </Dialog>
  );
}
