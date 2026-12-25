import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Boxes, Clock, Download, Plus } from "lucide-react";
import { api } from "../lib/api";
import { useAccounts, useInstances } from "../lib/hooks";
import { useApp } from "../lib/store";
import { useShallow } from "zustand/react/shallow";
import { formatBytes, formatPlayTime, loaderName, relativeTime } from "../lib/format";
import { Button, ErrorState, InstanceIcon, Progress, Spinner } from "../components/ui";
import { LaunchButton } from "../components/LaunchButton";

const CreateInstanceDialog = lazy(() => import("../dialogs/CreateInstance").then((m) => ({ default: m.CreateInstanceDialog })));

export function HomePage() {
  const instances = useInstances();
  const accounts = useAccounts();
  const { navigate, settings, targetInstance, setTargetInstance } = useApp(
    useShallow((s) => ({ navigate: s.navigate, settings: s.settings, targetInstance: s.targetInstance, setTargetInstance: s.setTargetInstance })),
  );
  const [creating, setCreating] = useState(false);

  const list = useMemo(() => instances.data ?? [], [instances.data]);
  const current = useMemo(() => {
    const byId = list.find((i) => i.id === (targetInstance ?? settings?.selectedInstance));
    if (byId) return byId;
    return list.reduce<typeof list[number] | undefined>((latest, item) =>
      !latest || (item.lastPlayed ?? item.createdAt) > (latest.lastPlayed ?? latest.createdAt) ? item : latest, undefined);
  }, [list, targetInstance, settings?.selectedInstance]);
  const recent = useMemo(() => list.filter((i) => i.lastPlayed).sort((a, b) => (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0)).slice(0, 5), [list]);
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
        <div className="spacer" />
        {current && <Button onClick={() => setCreating(true)}><Plus size={15} /> 新建实例</Button>}
      </div>
      <section className="hero">
        {current ? (
          <>
            <div className="row hero-info">
              <InstanceIcon inst={current} size="lg" data={icon.data} />
              <div className="grow">
                <h2 className="ellipsis" title={current.name}>{current.name}</h2>
                <div className="hero-meta">Minecraft {current.mcVersion} · {loaderName[current.loader]} {current.loaderVersion} {current.optifine && "· OptiFine"}</div>
              </div>
            </div>
            <div className="row row-wrap hero-actions">
              <LaunchButton inst={current} size="lg" />
              <Button onClick={() => navigate({ page: "instance", instanceId: current.id })}>管理实例</Button>
              {list.length > 1 && (
                <select className="select" value={current.id} onChange={(e) => setTargetInstance(e.target.value)} aria-label="切换实例">
                  {list.map((i) => <option key={i.id} value={i.id}>{i.name}</option>)}
                </select>
              )}
            </div>
          </>
        ) : (
          <>
            <div>
              <h2>创建第一个游戏实例</h2>
              <p className="hero-meta">每个实例都有独立的模组、配置和存档。</p>
            </div>
            <div className="row hero-actions">
              <Button size="lg" variant="primary" onClick={() => setCreating(true)}><Plus size={16} /> 新建实例</Button>
              <Button onClick={() => navigate({ page: "instances" })}>前往实例库</Button>
            </div>
          </>
        )}
      </section>
      {!account && accounts.isSuccess && (
        <div className="row panel panel-pad section">
          <span className="grow">启动游戏前，请先添加 Microsoft 或离线账户。</span>
          <Button onClick={() => navigate({ page: "accounts" })}>添加账户</Button>
        </div>
      )}
      <div className="stat-row section">
        <button className="stat panel" onClick={() => navigate({ page: "instances" })}>
          <Boxes size={18} /><span>游戏实例<strong>{list.length} 个</strong></span>
        </button>
        <div className="stat panel">
          <Clock size={18} /><span>总游玩时间<strong>{formatPlayTime(list.reduce((sum, i) => sum + i.playTimeSecs, 0))}</strong></span>
        </div>
        <TaskSummary />
      </div>
      {recent.length > 0 && (
        <section>
          <div className="row recent-heading">
            <h2 className="grow">最近游玩</h2>
            <Button variant="ghost" size="sm" onClick={() => navigate({ page: "instances" })}>全部实例 →</Button>
          </div>
          <div className="list">
            {recent.map((i) => (
              <div key={i.id} className="list-row recent-row">
                <button className="row grow recent-link" onClick={() => navigate({ page: "instance", instanceId: i.id })}>
                  <InstanceIcon inst={i} size="sm" data={current?.id === i.id ? icon.data : undefined} />
                  <span className="grow ellipsis">
                    <strong>{i.name}</strong>
                    <span className="small muted">{i.mcVersion} · {loaderName[i.loader]} · {formatPlayTime(i.playTimeSecs)}</span>
                  </span>
                  <span className="small muted">{relativeTime(i.lastPlayed)}</span>
                </button>
                <LaunchButton inst={i} size="sm" />
              </div>
            ))}
          </div>
        </section>
      )}
      {creating && <Suspense fallback={<Spinner />}><CreateInstanceDialog open onOpenChange={setCreating} /></Suspense>}
    </div>
  );
}

function TaskSummary() {
  const active = useApp((s) => s.activeJobs);
  const navigate = useApp((s) => s.navigate);
  const job = active.find((j) => j.state === "downloading" || j.state === "installing") ?? active[0];
  return (
    <button className="stat panel" onClick={() => navigate({ page: "downloads" })}>
      <Download size={18} />
      <span className="grow">
        下载任务 {active.length > 0 && `· ${active.length}`}
        <strong className="ellipsis" title={job?.title}>
          {!job ? "暂无任务" : job.state === "paused" ? "已暂停" : job.state === "queued" ? "排队中" :
            job.state === "installing" ? "安装中" : job.totalBytes ? `${formatBytes(job.doneBytes)} / ${formatBytes(job.totalBytes)}` : job.title}
        </strong>
        {job && job.state === "downloading" && <Progress value={job.totalBytes ? job.doneBytes / job.totalBytes : 0} indeterminate={!job.totalBytes} />}
      </span>
    </button>
  );
}
