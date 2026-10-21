import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openPath } from "@tauri-apps/plugin-opener";
import { Archive, FolderOpen, RotateCcw, Trash2 } from "lucide-react";
import { api, type Backup, type Instance } from "../../lib/api";
import { useAction } from "../../lib/hooks";
import { useApp } from "../../lib/store";
import { formatBytes, relativeTime } from "../../lib/format";
import { Button, Confirm, Empty, ErrorState, Spinner, Switch } from "../../components/ui";

export function WorldsTab({ inst }: { inst: Instance }) {
  const worlds = useQuery({ queryKey: ["worlds", inst.id], queryFn: () => api.listWorlds(inst.id) });
  const backups = useQuery({ queryKey: ["backups", inst.id], queryFn: () => api.listBackups(inst.id) });
  const { run, busy } = useAction();
  const qc = useQueryClient();
  const running = useApp((s) => s.running[inst.id]);
  const [restore, setRestore] = useState<Backup | null>(null);
  const [del, setDel] = useState<Backup | null>(null);
  const refresh = () => { qc.invalidateQueries({ queryKey: ["worlds", inst.id] }); qc.invalidateQueries({ queryKey: ["backups", inst.id] }); };
  const backupOnLaunch = inst.settings.backupBeforeLaunch ?? useApp.getState().settings?.backupBeforeLaunch ?? false;

  return (
    <div className="page-narrow">
      <div className="row" style={{ marginBottom: 12 }}>
        <div className="grow row small subtle">
          <Switch checked={backupOnLaunch} label="启动前自动备份" onChange={(v) => run(async () => { await api.updateInstance(inst.id, { settings: { ...inst.settings, backupBeforeLaunch: v } }); qc.invalidateQueries({ queryKey: ["instances"] }); })} />
          启动前自动备份全部存档（按设置保留最近几份）
        </div>
        <Button onClick={() => run(async () => openPath(await api.instancePath(inst.id, "saves")))}><FolderOpen size={15} /> 存档文件夹</Button>
      </div>
      <div className="section">
        <div className="section-title">存档</div>
        {worlds.isLoading ? <Spinner /> : worlds.error ? <ErrorState error={worlds.error} onRetry={() => worlds.refetch()} /> : (worlds.data ?? []).length === 0 ? (
          <div className="panel"><Empty title="还没有存档">进入游戏创建世界后会显示在这里。</Empty></div>
        ) : (
          <div className="list">
            {worlds.data!.map((w) => (
              <div key={w.name} className="list-row">
                <div className="grow"><div className="ellipsis">{w.name}</div><div className="small muted">{formatBytes(w.sizeBytes)} · 修改于 {relativeTime(w.lastModified)}</div></div>
                <Button size="sm" busy={busy} onClick={async () => { await run(() => api.backupWorld(inst.id, w.name), { success: `已备份 ${w.name}` }); refresh(); }}><Archive size={14} /> 备份</Button>
              </div>
            ))}
          </div>
        )}
      </div>
      <div className="section">
        <div className="section-title">备份</div>
        {(backups.data ?? []).length === 0 ? <p className="hint">暂无备份。</p> : (
          <div className="list">
            {backups.data!.map((b) => (
              <div key={b.fileName} className="list-row">
                <div className="grow"><div className="ellipsis">{b.world}</div><div className="small muted">{relativeTime(b.createdAt)} · {formatBytes(b.sizeBytes)} · {b.fileName}</div></div>
                <Button size="sm" disabledReason={running ? "游戏运行中" : null} onClick={() => setRestore(b)}><RotateCcw size={14} /> 恢复</Button>
                <Button size="sm" variant="ghost" icon aria-label="删除备份" onClick={() => setDel(b)}><Trash2 size={14} /></Button>
              </div>
            ))}
          </div>
        )}
      </div>
      <Confirm open={!!restore} onOpenChange={(o) => !o && setRestore(null)} title={`恢复“${restore?.world}”？`} confirmLabel="恢复" busy={busy}
        onConfirm={async () => { await run(() => api.restoreBackup(inst.id, restore!.fileName), { success: "已恢复存档" }); setRestore(null); refresh(); }}>
        <p className="subtle">当前的同名存档会先自动备份，然后被替换为 {restore && relativeTime(restore.createdAt)} 的版本。</p>
      </Confirm>
      <Confirm open={!!del} onOpenChange={(o) => !o && setDel(null)} danger title="删除这个备份？" confirmLabel="删除" busy={busy}
        onConfirm={async () => { await run(() => api.deleteBackup(inst.id, del!.fileName)); setDel(null); refresh(); }}>
        <p className="subtle">{del?.fileName}</p>
      </Confirm>
    </div>
  );
}
