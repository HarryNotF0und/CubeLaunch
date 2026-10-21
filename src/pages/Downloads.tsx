import { useState } from "react";
import { Download, Pause, Play, RotateCw, Trash2, X } from "lucide-react";
import { api, type Job, type JobState } from "../lib/api";
import { useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { formatBytes, formatDuration, formatSpeed, relativeTime } from "../lib/format";
import { Button, Empty, Progress } from "../components/ui";

const groups: { id: string; label: string; states: JobState[] }[] = [
  { id: "active", label: "进行中", states: ["downloading", "installing"] },
  { id: "queued", label: "等待 / 暂停", states: ["queued", "paused"] },
  { id: "failed", label: "失败", states: ["failed"] },
  { id: "done", label: "已完成", states: ["done", "cancelled"] },
];

const stateText: Record<JobState, string> = {
  queued: "等待中",
  downloading: "下载中",
  installing: "安装中",
  paused: "已暂停",
  done: "已完成",
  failed: "失败",
  cancelled: "已取消",
};

export function DownloadsPage() {
  const jobs = useApp((s) => s.jobs);
  const { run } = useAction();
  const hasFinished = jobs.some((j) => ["done", "failed", "cancelled"].includes(j.state));
  return (
    <div className="page page-narrow">
      <div className="page-header">
        <h1>下载任务</h1>
        <div className="spacer" />
        <Button disabledReason={!hasFinished ? "没有已结束的任务" : null} onClick={() => run(() => api.clearJobs())}><Trash2 size={14} /> 清除已结束</Button>
      </div>
      <p className="hint" style={{ marginBottom: 16 }}>任务在后台运行，切换页面或关闭窗口不会丢失。未完成的下载会在重启后显示为“已暂停”，可以继续。</p>
      {jobs.length === 0 ? (
        <div className="panel"><Empty icon={<Download size={36} />} title="没有任务">安装实例、模组或 Java 时，任务会显示在这里。</Empty></div>
      ) : (
        groups.map((g) => {
          const list = jobs.filter((j) => g.states.includes(j.state));
          if (!list.length) return null;
          return (
            <div key={g.id} className="section">
              <div className="section-title">{g.label}（{list.length}）</div>
              <div className="list">{list.map((j) => <JobRow key={j.id} job={j} />)}</div>
            </div>
          );
        })
      )}
    </div>
  );
}

function JobRow({ job }: { job: Job }) {
  const { run, busy } = useAction();
  const [showErr, setShowErr] = useState(false);
  const act = (a: "pause" | "resume" | "cancel" | "retry" | "remove") => run(() => api.jobAction(job.id, a));
  const pct = job.totalBytes ? job.doneBytes / job.totalBytes : 0;
  const active = ["queued", "downloading", "installing", "paused"].includes(job.state);
  return (
    <div className="list-row" style={{ alignItems: "flex-start", flexDirection: "column", gap: 6 }}>
      <div className="row" style={{ width: "100%" }}>
        <div className="grow" style={{ minWidth: 0 }}>
          <div className="row"><strong className="ellipsis">{job.title}</strong><span className={`badge ${job.state === "failed" ? "danger" : job.state === "done" ? "accent" : job.state === "paused" ? "warn" : ""}`}>{stateText[job.state]}</span></div>
          <div className="small muted">
            {[
              active && job.phase,
              job.totalFiles > 0 && `${job.doneFiles}/${job.totalFiles} 个文件`,
              job.totalBytes > 0 && `${formatBytes(job.doneBytes)} / ${formatBytes(job.totalBytes)}`,
              job.state === "downloading" && job.speed > 0 && formatSpeed(job.speed),
              job.etaSecs != null && `剩余约 ${formatDuration(job.etaSecs)}`,
              !active && relativeTime(job.updatedAt),
            ].filter(Boolean).join(" · ")}
          </div>
        </div>
        {job.state === "downloading" || job.state === "queued" ? <Button size="sm" variant="ghost" busy={busy} onClick={() => act("pause")} aria-label="暂停"><Pause size={14} /> 暂停</Button> : null}
        {job.state === "installing" && <Button size="sm" variant="ghost" disabledReason="安装阶段无法暂停，避免文件不完整"><Pause size={14} /> 暂停</Button>}
        {job.state === "paused" && <Button size="sm" busy={busy} onClick={() => act("resume")}><Play size={14} /> 继续</Button>}
        {active && <Button size="sm" variant="ghost" busy={busy} onClick={() => act("cancel")} aria-label="取消"><X size={14} /> 取消</Button>}
        {(job.state === "failed" || job.state === "cancelled") && <Button size="sm" busy={busy} onClick={() => act("retry")}><RotateCw size={14} /> 重试</Button>}
        {!active && <Button size="sm" variant="ghost" icon busy={busy} onClick={() => act("remove")} aria-label="移除记录"><X size={14} /></Button>}
      </div>
      {active && <div style={{ width: "100%" }}><Progress value={pct} indeterminate={job.state === "installing" || (job.state === "downloading" && !job.totalBytes)} /></div>}
      {job.error && (
        <div className="small" style={{ color: "var(--danger)", width: "100%" }}>
          {job.error.message}
          {job.error.detail && <button className="btn btn-ghost btn-sm" onClick={() => setShowErr(!showErr)}>{showErr ? "隐藏详情" : "技术详情"}</button>}
          {showErr && <pre className="mono selectable" style={{ whiteSpace: "pre-wrap", color: "var(--text-2)", maxHeight: 200, overflow: "auto" }}>{job.error.detail}</pre>}
        </div>
      )}
    </div>
  );
}
