import * as Tabs from "@radix-ui/react-tabs";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, FolderOpen, Star } from "lucide-react";
import { openPath } from "@tauri-apps/plugin-opener";
import { api } from "../lib/api";
import { useAction, useInstances } from "../lib/hooks";
import { isActiveJob, useApp } from "../lib/store";
import { formatPlayTime, loaderName, relativeTime } from "../lib/format";
import { Button, Empty, InstanceIcon, Progress, Spinner } from "../components/ui";
import { LaunchButton } from "../components/LaunchButton";
import { InstanceMenu } from "./Instances";
import { Overview } from "./instance/Overview";
import { ContentTab } from "./instance/ContentTab";
import { WorldsTab } from "./instance/Worlds";
import { JavaMemoryTab } from "./instance/JavaMemory";
import { LogsTab } from "./instance/Logs";
import { ScreenshotsTab } from "./instance/Screenshots";

const tabs = [
  { id: "overview", label: "概览" },
  { id: "mods", label: "模组" },
  { id: "shaders", label: "光影包" },
  { id: "resourcepacks", label: "资源包" },
  { id: "worlds", label: "存档" },
  { id: "java", label: "Java 与内存" },
  { id: "logs", label: "日志" },
  { id: "screenshots", label: "截图" },
];

export function InstanceDetail({ id, tab = "overview" }: { id: string; tab?: string }) {
  const instances = useInstances();
  const navigate = useApp((s) => s.navigate);
  const isRunning = useApp((s) => !!s.running[id]);
  const job = useApp((s) => s.jobs.find((j) => j.instanceId === id && isActiveJob(j.state)));
  const { run } = useAction();
  const inst = instances.data?.find((i) => i.id === id);
  const icon = useQuery({ queryKey: ["icon", id], queryFn: () => api.instanceIconData(id), enabled: inst?.icon === "custom" });

  if (instances.isLoading) return <div className="page"><Spinner /></div>;
  if (!inst) return <div className="page"><Empty title="实例不存在" action={<Button onClick={() => navigate({ page: "instances" })}>返回实例库</Button>}>它可能已被删除。</Empty></div>;

  return (
    <div className="page">
      <div className="page-header" style={{ alignItems: "flex-start" }}>
        <Button variant="ghost" icon onClick={() => navigate({ page: "instances" })} aria-label="返回"><ArrowLeft size={16} /></Button>
        <InstanceIcon inst={inst} size="lg" data={icon.data} />
        <div className="grow" style={{ minWidth: 0 }}>
          <div className="row">
            <h1 className="ellipsis">{inst.name}</h1>
            <button className="btn btn-ghost btn-icon btn-sm" aria-label={inst.favorite ? "取消收藏" : "收藏"} onClick={() => run(async () => { await api.updateInstance(inst.id, { favorite: !inst.favorite }); instances.refetch(); })}>
              <Star size={15} className={inst.favorite ? "fav" : ""} fill={inst.favorite ? "currentColor" : "none"} />
            </button>
          </div>
          <div className="row subtle small row-wrap" style={{ marginTop: 2 }}>
            <span>Minecraft {inst.mcVersion}</span>·<span>{loaderName[inst.loader]} {inst.loaderVersion ?? ""}</span>
            {inst.optifine && <span className="badge">OptiFine {inst.optifine}</span>}
            {inst.group && <span className="badge">{inst.group}</span>}
            {isRunning && <span className="badge accent">运行中</span>}
            <span>·</span><span>游玩 {formatPlayTime(inst.playTimeSecs)}</span><span>·</span><span>{inst.lastPlayed ? `上次游玩 ${relativeTime(inst.lastPlayed)}` : "从未游玩"}</span>
          </div>
          {job && (
            <div style={{ marginTop: 8, maxWidth: 420 }}>
              <div className="row small"><span className="grow">{job.phase || job.title}</span><span className="muted">{job.totalBytes ? `${Math.floor((job.doneBytes / job.totalBytes) * 100)}%` : ""}</span></div>
              <Progress value={job.totalBytes ? job.doneBytes / job.totalBytes : 0} indeterminate={job.state === "installing" || !job.totalBytes} />
            </div>
          )}
        </div>
        <Button onClick={() => run(async () => openPath(await api.instancePath(inst.id)))}><FolderOpen size={15} /> 打开文件夹</Button>
        <LaunchButton inst={inst} />
        <InstanceMenu inst={inst} />
      </div>
      <Tabs.Root value={tab} onValueChange={(t) => navigate({ page: "instance", instanceId: id, tab: t })}>
        <Tabs.List className="tabs-list" aria-label="实例页签">
          {tabs.map((t) => <Tabs.Trigger key={t.id} value={t.id} className="tab">{t.label}</Tabs.Trigger>)}
        </Tabs.List>
        <Tabs.Content value="overview"><Overview inst={inst} /></Tabs.Content>
        <Tabs.Content value="mods"><ContentTab inst={inst} kind="mod" /></Tabs.Content>
        <Tabs.Content value="shaders"><ContentTab inst={inst} kind="shader" /></Tabs.Content>
        <Tabs.Content value="resourcepacks"><ContentTab inst={inst} kind="resourcepack" /></Tabs.Content>
        <Tabs.Content value="worlds"><WorldsTab inst={inst} /></Tabs.Content>
        <Tabs.Content value="java"><JavaMemoryTab inst={inst} /></Tabs.Content>
        <Tabs.Content value="logs"><LogsTab inst={inst} /></Tabs.Content>
        <Tabs.Content value="screenshots"><ScreenshotsTab inst={inst} /></Tabs.Content>
      </Tabs.Root>
    </div>
  );
}
