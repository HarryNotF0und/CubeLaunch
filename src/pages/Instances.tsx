import { useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Boxes, FolderOpen, LayoutGrid, List, MoreHorizontal, Plus, Star, Upload } from "lucide-react";
import { openPath } from "@tauri-apps/plugin-opener";
import { api, type Instance } from "../lib/api";
import { useAction, useInstances } from "../lib/hooks";
import { useApp } from "../lib/store";
import { useShallow } from "zustand/react/shallow";
import { formatPlayTime, loaderName, relativeTime } from "../lib/format";
import { Button, Empty, ErrorState, InstanceIcon, Menu, MenuItem, MenuSep, SearchInput, Spinner } from "../components/ui";
import { LaunchButton } from "../components/LaunchButton";
import { CreateInstanceDialog } from "../dialogs/CreateInstance";
import { CopyInstanceDialog, DeleteInstanceDialog, ExportInstanceDialog, RenameDialog } from "../dialogs/InstanceDialogs";
import { ImportDialog } from "../dialogs/ImportDialog";

const stateLabel: Record<string, string> = { pending: "未安装", installing: "安装中", ready: "", broken: "需要修复" };

export function InstancesPage() {
  const instances = useInstances();
  const { navigate, settings, setSettings, running } = useApp(useShallow((s) => ({ navigate: s.navigate, settings: s.settings, setSettings: s.setSettings, running: s.running })));
  const [q, setQ] = useState("");
  const [loader, setLoader] = useState("all");
  const [group, setGroup] = useState("all");
  const [creating, setCreating] = useState(false);
  const [importing, setImporting] = useState(false);
  const view = settings?.instanceView ?? "grid";

  const groups = useMemo(() => [...new Set((instances.data ?? []).map((i) => i.group).filter(Boolean) as string[])].sort(), [instances.data]);
  const list = useMemo(() => {
    const s = q.trim().toLowerCase();
    return (instances.data ?? []).filter(
      (i) =>
        (!s || i.name.toLowerCase().includes(s) || i.mcVersion.includes(s)) &&
        (loader === "all" || i.loader === loader) &&
        (group === "all" || (group === "none" ? !i.group : i.group === group)),
    );
  }, [instances.data, q, loader, group]);

  function setView(v: "grid" | "list") {
    if (!settings || v === view) return;
    const s = { ...settings, instanceView: v };
    setSettings(s);
    api.saveSettings(s).catch(() => {});
  }

  return (
    <div className="page">
      <div className="page-header">
        <h1>实例库</h1>
        <span className="badge">{list.length === instances.data?.length ? list.length : `${list.length} / ${instances.data?.length ?? 0}`}</span>
        <div className="spacer" />
        <Button onClick={() => setImporting(true)}><Upload size={15} /> 导入</Button>
        <Button variant="primary" onClick={() => setCreating(true)}><Plus size={15} /> 新建实例</Button>
      </div>
      <div className="row row-wrap section" style={{ marginBottom: 16 }}>
        <SearchInput value={q} onChange={setQ} placeholder="搜索实例名称或版本" />
        <select className="select" value={loader} onChange={(e) => setLoader(e.target.value)} aria-label="按加载器筛选">
          <option value="all">全部加载器</option>
          {Object.entries(loaderName).filter(([k]) => k !== "quilt").map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        <select className="select" value={group} onChange={(e) => setGroup(e.target.value)} aria-label="按分组筛选">
          <option value="all">全部分组</option>
          <option value="none">未分组</option>
          {groups.map((g) => <option key={g} value={g}>{g}</option>)}
        </select>
        <div className="btn-group" aria-label="视图">
          <button className={`btn btn-icon ${view === "grid" ? "active" : ""}`} onClick={() => setView("grid")} title="卡片视图" aria-pressed={view === "grid"}><LayoutGrid size={15} /></button>
          <button className={`btn btn-icon ${view === "list" ? "active" : ""}`} onClick={() => setView("list")} title="列表视图" aria-pressed={view === "list"}><List size={15} /></button>
        </div>
      </div>

      {instances.isLoading ? (
        <Spinner label="正在读取实例" />
      ) : instances.error ? (
        <ErrorState error={instances.error} onRetry={() => instances.refetch()} />
      ) : (instances.data ?? []).length === 0 ? (
        <div className="panel">
          <Empty icon={<Boxes size={40} />} title="暂无实例" action={<div className="row"><Button onClick={() => setImporting(true)}>导入</Button><Button variant="primary" onClick={() => setCreating(true)}>新建实例</Button></div>}>
            新建一个实例，或导入整合包、其他启动器的实例。
          </Empty>
        </div>
      ) : list.length === 0 ? (
        <div className="panel"><Empty title="没有匹配的实例" action={<Button onClick={() => { setQ(""); setLoader("all"); setGroup("all"); }}>清除筛选</Button>}>试试调整搜索词或筛选条件。</Empty></div>
      ) : view === "grid" ? (
        <div className="inst-grid">
          {list.map((i) => (
            <div key={i.id} className="inst-card" onClick={() => navigate({ page: "instance", instanceId: i.id })} onKeyDown={(e) => { if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); navigate({ page: "instance", instanceId: i.id }); } }} tabIndex={0} role="button" aria-label={i.name}>
              <div className="row">
                <InstanceIcon inst={i} />
                <div className="grow" style={{ minWidth: 0 }}>
                  <div className="row"><strong className="ellipsis">{i.name}</strong>{i.favorite && <Star size={13} className="fav" fill="currentColor" />}</div>
                  <div className="meta ellipsis">{i.mcVersion} · {loaderName[i.loader]}</div>
                </div>
              </div>
              <div className="meta row">
                {running[i.id] ? <span className="badge accent">运行中</span> : stateLabel[i.installState] ? <span className={`badge ${i.installState === "broken" ? "danger" : "warn"}`}>{stateLabel[i.installState]}</span> : <span>{i.lastPlayed ? relativeTime(i.lastPlayed) : "从未游玩"}</span>}
                {i.group && <span className="badge">{i.group}</span>}
              </div>
              <div className="actions" onClick={(e) => e.stopPropagation()}>
                <LaunchButton inst={i} size="sm" />
                <span className="grow" />
                <InstanceMenu inst={i} />
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="list">
          {list.map((i) => (
            <div key={i.id} className="list-row clickable instance-row" tabIndex={0} role="button" aria-label={i.name} onKeyDown={(e) => { if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); navigate({ page: "instance", instanceId: i.id }); } }} onClick={() => navigate({ page: "instance", instanceId: i.id })}>
              <InstanceIcon inst={i} size="sm" />
              <div className="grow" style={{ minWidth: 0 }}>
                <div className="row"><span className="ellipsis">{i.name}</span>{i.favorite && <Star size={13} className="fav" fill="currentColor" />}{i.group && <span className="badge">{i.group}</span>}</div>
              </div>
              <span className="small subtle" style={{ width: 150 }}>{i.mcVersion} · {loaderName[i.loader]}</span>
              <span className="small muted" style={{ width: 90 }}>{formatPlayTime(i.playTimeSecs)}</span>
              <span className="small muted" style={{ width: 80 }}>{running[i.id] ? "运行中" : stateLabel[i.installState] || (i.lastPlayed ? relativeTime(i.lastPlayed) : "从未游玩")}</span>
              <div className="row" onClick={(e) => e.stopPropagation()}>
                <LaunchButton inst={i} size="sm" />
                <InstanceMenu inst={i} />
              </div>
            </div>
          ))}
        </div>
      )}
      {creating && <CreateInstanceDialog open onOpenChange={setCreating} />}
      {importing && <ImportDialog open onOpenChange={setImporting} />}
    </div>
  );
}

export function InstanceMenu({ inst }: { inst: Instance }) {
  const [dialog, setDialog] = useState<null | "rename" | "copy" | "delete" | "export">(null);
  const { run } = useAction();
  const qc = useQueryClient();
  return (
    <>
      <Menu trigger={<button className="btn btn-ghost btn-icon btn-sm" aria-label="更多操作"><MoreHorizontal size={16} /></button>}>
        <MenuItem onSelect={() => run(async () => openPath(await api.instancePath(inst.id)))}><FolderOpen size={14} /> 打开文件夹</MenuItem>
        <MenuItem onSelect={() => run(async () => { await api.updateInstance(inst.id, { favorite: !inst.favorite }); qc.invalidateQueries({ queryKey: ["instances"] }); })}>
          <Star size={14} /> {inst.favorite ? "取消收藏" : "收藏"}
        </MenuItem>
        <MenuItem onSelect={() => setDialog("rename")}>重命名与分组</MenuItem>
        <MenuItem onSelect={() => setDialog("copy")}>复制实例</MenuItem>
        <MenuItem onSelect={() => setDialog("export")}>导出</MenuItem>
        <MenuSep />
        <MenuItem danger onSelect={() => setDialog("delete")}>删除实例</MenuItem>
      </Menu>
      {dialog === "rename" && <RenameDialog inst={inst} onClose={() => setDialog(null)} />}
      {dialog === "copy" && <CopyInstanceDialog inst={inst} onClose={() => setDialog(null)} />}
      {dialog === "delete" && <DeleteInstanceDialog inst={inst} onClose={() => setDialog(null)} />}
      {dialog === "export" && <ExportInstanceDialog inst={inst} onClose={() => setDialog(null)} />}
    </>
  );
}
