import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { convertFileSrc } from "@tauri-apps/api/core";
import { openPath } from "@tauri-apps/plugin-opener";
import { FolderOpen, Trash2, X } from "lucide-react";
import { api, type Instance, type Screenshot } from "../../lib/api";
import { useAction } from "../../lib/hooks";
import { formatBytes, relativeTime } from "../../lib/format";
import { Button, Confirm, Empty, ErrorState, Spinner } from "../../components/ui";

export function ScreenshotsTab({ inst }: { inst: Instance }) {
  const q = useQuery({ queryKey: ["screenshots", inst.id], queryFn: () => api.listScreenshots(inst.id) });
  const [view, setView] = useState<Screenshot | null>(null);
  const [del, setDel] = useState<Screenshot | null>(null);
  const [limit, setLimit] = useState(60);
  const { run, busy } = useAction();
  const qc = useQueryClient();
  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        <span className="grow small muted">{q.data?.length ?? 0} 张截图（游戏内按 F2 截图）</span>
        <Button onClick={() => run(async () => openPath(await api.instancePath(inst.id, "screenshots")))}><FolderOpen size={15} /> 打开文件夹</Button>
      </div>
      {q.isLoading ? <Spinner /> : q.error ? <ErrorState error={q.error} onRetry={() => q.refetch()} /> : (q.data ?? []).length === 0 ? (
        <div className="panel"><Empty title="还没有截图" /></div>
      ) : (
        <>
          <div className="shots">
            {q.data!.slice(0, limit).map((s) => (
              <button key={s.name} className="shot" onClick={() => setView(s)} title={s.name} style={{ padding: 0 }}>
                <img src={convertFileSrc(s.path)} alt={s.name} loading="lazy" />
              </button>
            ))}
          </div>
          {q.data!.length > limit && <div className="row" style={{ justifyContent: "center", marginTop: 12 }}><Button onClick={() => setLimit(limit + 60)}>加载更多</Button></div>}
        </>
      )}
      {view && (
        <div className="lightbox" onClick={() => setView(null)} role="dialog" aria-label={view.name}>
          <div className="col" style={{ alignItems: "center" }} onClick={(e) => e.stopPropagation()}>
            <img src={convertFileSrc(view.path)} alt={view.name} />
            <div className="row" style={{ color: "#fff" }}>
              <span className="small">{view.name} · {formatBytes(view.sizeBytes)} · {relativeTime(view.modified)}</span>
              <Button size="sm" variant="danger" onClick={() => setDel(view)}><Trash2 size={13} /> 删除</Button>
              <Button size="sm" onClick={() => setView(null)}><X size={13} /> 关闭</Button>
            </div>
          </div>
        </div>
      )}
      <Confirm open={!!del} onOpenChange={(o) => !o && setDel(null)} danger title="删除这张截图？" confirmLabel="删除" busy={busy}
        onConfirm={async () => { await run(() => api.deleteScreenshot(inst.id, del!.name)); setDel(null); setView(null); qc.invalidateQueries({ queryKey: ["screenshots", inst.id] }); }} />
    </div>
  );
}
