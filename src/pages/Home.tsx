import { useEffect, useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { Boxes, Clock, Download, Plus, UserRound } from "lucide-react";
import { api } from "../lib/api";
import { useAccounts, useInstances } from "../lib/hooks";
import { isActiveJob, useApp } from "../lib/store";
import { useShallow } from "zustand/react/shallow";
import { formatBytes, formatPlayTime, loaderName, relativeTime } from "../lib/format";
import { Button, Empty, ErrorState, InstanceIcon, Progress, Spinner } from "../components/ui";
import { LaunchButton } from "../components/LaunchButton";
import { CreateInstanceDialog } from "../dialogs/CreateInstance";
import { useState } from "react";

export function HomePage() {
  const instances = useInstances();
  const accounts = useAccounts();
  const { navigate, settings, targetInstance, setTargetInstance } = useApp(
    useShallow((s) => ({ navigate: s.navigate, settings: s.settings, targetInstance: s.targetInstance, setTargetInstance: s.setTargetInstance })),
  );
  const active = useApp(useShallow((s) => s.jobs.filter((j) => isActiveJob(j.state))));
  const [creating, setCreating] = useState(false);

  const list = useMemo(() => instances.data ?? [], [instances.data]);
  const current = useMemo(() => {
    const byId = list.find((i) => i.id === (targetInstance ?? settings?.selectedInstance));
    if (byId) return byId;
    return [...list].sort((a, b) => (b.lastPlayed ?? b.createdAt) - (a.lastPlayed ?? a.createdAt))[0];
  }, [list, targetInstance, settings?.selectedInstance]);
  const recent = useMemo(() => [...list].filter((i) => i.lastPlayed).sort((a, b) => (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0)).slice(0, 5), [list]);
  const icon = useQuery({ queryKey: ["icon", current?.id], queryFn: () => api.instanceIconData(current!.id), enabled: current?.icon === "custom" });
  const account = accounts.data?.find((a) => a.active);

  useEffect(() => {
    if (current && !targetInstance) setTargetInstance(current.id);
  }, [current, targetInstance, setTargetInstance]);

  if (instances.isLoading) return <div className="page"><Spinner label="正在读取实例" /></div>;
  if (instances.error) return <div className="page"><ErrorState error={instances.error} onRetry={() => instances.refetch()} /></div>;

  return (
    <div className="page">
      <div className="page-header">
        <h1>主页</h1>
      </div>
      {!current ? (
        <div className="panel" style={{ marginBottom: "var(--sp5)" }}>
          <Empty icon={<Boxes size={40} />} title="还没有游戏实例" action={<Button variant="primary" onClick={() => setCreating(true)}><Plus size={15} /> 新建实例</Button>}>
            实例是一个独立的游戏目录，拥有自己的模组、配置和存档。同一个 Minecraft 版本可以创建多个实例。
          </Empty>
        </div>
      ) : (
        <div className="hero">
          <InstanceIcon inst={current} size="lg" data={icon.data} />
          <div className="grow" style={{ minWidth: 0 }}>
            <div className="title ellipsis">{current.name}</div>
            <div className="row subtle row-wrap" style={{ marginTop: 4 }}>
              <span>Minecraft {current.mcVersion}</span>
              <span>·</span>
              <span>{loaderName[current.loader]}{current.loaderVersion ? ` ${current.loaderVersion}` : ""}</span>
              {current.optifine && <span className="badge">OptiFine</span>}
              <span>·</span>
              <span>{current.lastPlayed ? `上次游玩 ${relativeTime(current.lastPlayed)}` : "从未游玩"}</span>
            </div>
            <div className="row" style={{ marginTop: 14 }}>
              <LaunchButton inst={current} size="lg" />
              <Button onClick={() => navigate({ page: "instance", instanceId: current.id })}>管理实例</Button>
              {list.length > 1 && (
                <select className="select" value={current.id} onChange={(e) => setTargetInstance(e.target.value)} aria-label="切换实例" style={{ maxWidth: 220 }}>
                  {list.map((i) => (
                    <option key={i.id} value={i.id}>{i.name}</option>
                  ))}
                </select>
              )}
            </div>
          </div>
        </div>
      )}

      <div className="stat-row section">
        <div className="panel panel-pad">
          <div className="row subtle small"><UserRound size={14} /> 账户</div>
          {account ? (
            <div style={{ marginTop: 6 }}>
              <strong>{account.username}</strong>
              <div className="small muted">{account.kind === "msa" ? "Microsoft 正版" : "离线账户"}</div>
            </div>
          ) : (
            <div style={{ marginTop: 6 }}>
              <div className="small subtle">未添加账户</div>
              <Button size="sm" style={{ marginTop: 6 }} onClick={() => navigate({ page: "accounts" })}>添加账户</Button>
            </div>
          )}
        </div>
        <div className="panel panel-pad">
          <div className="row subtle small"><Download size={14} /> 任务</div>
          {active.length === 0 ? (
            <div className="small muted" style={{ marginTop: 6 }}>没有进行中的任务</div>
          ) : (
            <div className="col" style={{ marginTop: 6, gap: 6 }}>
              {active.slice(0, 2).map((j) => (
                <div key={j.id}>
                  <div className="row small"><span className="grow ellipsis">{j.title}</span><span className="muted">{j.totalBytes ? formatBytes(j.doneBytes) : ""}</span></div>
                  <Progress value={j.totalBytes ? j.doneBytes / j.totalBytes : 0} indeterminate={j.state === "installing" || !j.totalBytes} />
                </div>
              ))}
              <Button size="sm" variant="ghost" onClick={() => navigate({ page: "downloads" })}>查看全部</Button>
            </div>
          )}
        </div>
        <div className="panel panel-pad">
          <div className="row subtle small"><Clock size={14} /> 总游玩时间</div>
          <strong style={{ display: "block", marginTop: 6 }}>{formatPlayTime(list.reduce((s, i) => s + i.playTimeSecs, 0))}</strong>
          <div className="small muted">{list.length} 个实例</div>
        </div>
      </div>

      <div className="section">
        <div className="section-title">最近游玩</div>
        {recent.length === 0 ? (
          <div className="panel"><Empty title="还没有游玩记录">启动一次游戏后会显示在这里。</Empty></div>
        ) : (
          <div className="list">
            {recent.map((i) => (
              <div key={i.id} className="list-row clickable" onClick={() => navigate({ page: "instance", instanceId: i.id })}>
                <InstanceIcon inst={i} size="sm" />
                <div className="grow">
                  <div className="ellipsis">{i.name}</div>
                  <div className="small muted">{i.mcVersion} · {loaderName[i.loader]} · {formatPlayTime(i.playTimeSecs)}</div>
                </div>
                <span className="small muted">{relativeTime(i.lastPlayed)}</span>
                <div onClick={(e) => e.stopPropagation()}><LaunchButton inst={i} size="sm" /></div>
              </div>
            ))}
          </div>
        )}
      </div>
      <CreateInstanceDialog open={creating} onOpenChange={setCreating} />
    </div>
  );
}
