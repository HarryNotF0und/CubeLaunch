import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage, isAppError, type Instance, type PlanItem } from "../lib/api";
import { useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { formatBytes, kindName, loaderName } from "../lib/format";
import { Button, Dialog, Notice, Spinner } from "../components/ui";

/** Shows exactly which files will be added or replaced before installing. */
export function InstallPlanDialog({
  source,
  inst,
  projectId,
  versionId,
  kind,
  title,
  onClose,
}: {
  source: string;
  inst: Instance;
  projectId: string;
  versionId: string | null;
  kind: string;
  title: string;
  onClose: () => void;
}) {
  const plan = useQuery({
    queryKey: ["plan", source, inst.id, projectId, versionId, kind],
    queryFn: () => api.planInstall(source, inst.id, projectId, versionId, kind),
    retry: false,
  });
  const [optional, setOptional] = useState<string[]>([]);
  const { busy, run } = useAction();
  const qc = useQueryClient();
  const toast = useApp((s) => s.toast);
  const running = useApp((s) => s.running[inst.id]);

  async function confirm() {
    const ok = await run(async () => {
      let items: PlanItem[] = [...(plan.data?.items ?? [])];
      for (const pid of optional) {
        const p = await api.planInstall(source, inst.id, pid, null, "mod");
        for (const it of p.items) if (!items.some((x) => x.projectId === it.projectId)) items.push(it);
      }
      items = items.filter((x, i) => items.findIndex((y) => y.projectId === x.projectId) === i);
      return api.installContent(
        source,
        inst.id,
        items.map((i) => ({ projectId: i.projectId, versionId: i.version.id, kind: i.kind, title: i.title, reason: i.reason, clientSide: i.clientSide })),
      );
    });
    if (ok) {
      toast({ kind: "info", title: `正在安装到 ${inst.name}` });
      qc.invalidateQueries({ queryKey: ["content"] });
      onClose();
    }
  }

  const p = plan.data;
  const blocking = p && p.conflicts.length > 0;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      wide
      title={`安装 ${title}`}
      description={`目标实例：${inst.name}（${inst.mcVersion} · ${loaderName[inst.loader]}）`}
      footer={
        <>
          <Button onClick={onClose}>取消</Button>
          <Button variant="primary" busy={busy} disabledReason={!p ? "正在分析" : p.items.length === 0 ? "没有需要安装的文件" : running ? "游戏正在运行，请先退出" : null} onClick={confirm}>
            {blocking ? "仍然安装" : "安装"}
          </Button>
        </>
      }
    >
      {plan.isLoading ? (
        <Spinner label="正在解析依赖与兼容版本" />
      ) : plan.error ? (
        <Notice kind={isAppError(plan.error) && plan.error.code === "no_compatible_version" ? "warn" : "danger"} title="无法安装">
          {errorMessage(plan.error)}
        </Notice>
      ) : p ? (
        <div className="col" style={{ gap: 12 }}>
          <div>
            <div className="section-title">将要安装的文件</div>
            <div className="list">
              {p.items.map((i) => {
                const f = i.version.files.find((x) => x.primary) ?? i.version.files[0];
                return (
                  <div key={i.projectId} className="list-row">
                    <div className="grow" style={{ minWidth: 0 }}>
                      <div className="row"><strong className="ellipsis">{i.title}</strong><span className="badge">{kindName[i.kind] ?? i.kind}</span>{i.reason !== "requested" && <span className="badge info">{i.reason} 的前置</span>}</div>
                      <div className="small muted ellipsis">{i.version.versionNumber} · {f?.fileName} · {formatBytes(f?.size)}</div>
                    </div>
                    {i.replaces ? <span className="badge warn">替换 {i.replaces}</span> : <span className="badge accent">新增</span>}
                  </div>
                );
              })}
            </div>
            <p className="hint" style={{ marginTop: 6 }}>文件会下载并校验哈希后再放入实例。被替换的旧文件会保留，可在内容列表中回退。</p>
          </div>
          {p.satisfied.length > 0 && <p className="small subtle">已满足的前置：{p.satisfied.join("、")}</p>}
          {p.conflicts.map((c) => <Notice key={c} kind="danger" title="冲突">{c}</Notice>)}
          {p.unresolved.map((c) => <Notice key={c} kind="warn">{c}</Notice>)}
          {p.warnings.map((c) => <Notice key={c} kind="warn">{c}</Notice>)}
          {p.optional.length > 0 && (
            <div>
              <div className="section-title">可选前置（默认不安装）</div>
              {p.optional.map((o) => (
                <label key={o.projectId} className="check" style={{ display: "flex", marginBottom: 4 }}>
                  <input type="checkbox" disabled={o.installed} checked={o.installed || optional.includes(o.projectId)}
                    onChange={(e) => setOptional((x) => (e.target.checked ? [...x, o.projectId] : x.filter((y) => y !== o.projectId)))} />
                  {o.title || o.projectId} <span className="muted small">（{o.requiredBy} 可选{o.installed ? "，已安装" : ""}）</span>
                </label>
              ))}
            </div>
          )}
        </div>
      ) : null}
    </Dialog>
  );
}
