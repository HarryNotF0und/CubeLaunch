import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import { FileDown, Stethoscope } from "lucide-react";
import { api, type Finding, type Instance, type LogLine } from "../../lib/api";
import { useAction, useDebounced } from "../../lib/hooks";
import { appendLogs, filterLogs, parseLogFile } from "../../lib/logs";
import { useApp } from "../../lib/store";
import { formatBytes, relativeTime } from "../../lib/format";
import { Button, Empty, ErrorState, Notice, SearchInput, Spinner, Switch } from "../../components/ui";

const EMPTY_LINES: LogLine[] = [];

export function LogsTab({ inst }: { inst: Instance }) {
  const [source, setSource] = useState<string>("live");
  const [liveLines, setLines] = useState<LogLine[]>([]);
  const [liveError, setLiveError] = useState<unknown>(null);
  const [search, setSearch] = useState("");
  const [onlyProblems, setOnlyProblems] = useState(false);
  const [follow, setFollow] = useState(true);
  const [findings, setFindings] = useState<Finding[] | null>(null);
  const files = useQuery({ queryKey: ["logfiles", inst.id], queryFn: () => api.listLogFiles(inst.id) });
  const running = useApp((s) => s.running[inst.id]);
  const { run, busy } = useAction();
  const parent = useRef<HTMLDivElement>(null);
  const q = useDebounced(search, 200);

  const file = useQuery({
    queryKey: ["logfile", inst.id, source],
    queryFn: async () => parseLogFile(await api.readLogFile(inst.id, source)),
    enabled: source !== "live",
    gcTime: 0, // Do not retain multiple large historical logs in the query cache.
    retry: false,
  });
  const lines = source === "live" ? liveLines : file.data ?? EMPTY_LINES;

  // live buffer + streaming events
  useEffect(() => {
    if (source !== "live") return;
    let alive = true;
    setLiveError(null);
    api.gameLogs(inst.id).then((l) => { if (alive) setLines(l); }).catch((e) => { if (alive) setLiveError(e); });
    const un = listen<{ instanceId: string; lines: LogLine[] }>("game://log", (e) => {
      if (!alive || e.payload.instanceId !== inst.id) return;
      setLines((prev) => appendLogs(prev, e.payload.lines));
    });
    void un.catch((e) => { if (alive) setLiveError(e); });
    return () => {
      alive = false;
      void un.then((f) => f()).catch(() => {});
    };
  }, [source, inst.id]);

  const filtered = useMemo(() => filterLogs(lines, q, onlyProblems), [lines, q, onlyProblems]);

  const virt = useVirtualizer({ count: filtered.length, getScrollElement: () => parent.current, estimateSize: () => 19, overscan: 30 });
  useEffect(() => {
    if (follow && filtered.length) virt.scrollToIndex(filtered.length - 1, { align: "end" });
  }, [filtered, follow, virt]);

  async function analyze() {
    const f = await run(() => api.analyzeLog(lines.map((l) => l.text).join("\n")));
    if (f) setFindings(f);
  }
  async function exportBundle() {
    const dest = await save({ defaultPath: `${inst.name}-诊断.zip`, filters: [{ name: "zip", extensions: ["zip"] }] });
    if (dest) await run(() => api.exportDiagnostics(inst.id, dest), { success: "已导出脱敏后的诊断包" });
  }

  const highlight = (text: string) => {
    const s = q.trim();
    if (!s) return text;
    const i = text.toLowerCase().indexOf(s.toLowerCase());
    if (i < 0) return text;
    return (<>{text.slice(0, i)}<mark>{text.slice(i, i + s.length)}</mark>{text.slice(i + s.length)}</>);
  };

  return (
    <div>
      <div className="row log-toolbar" style={{ marginBottom: 10 }}>
        <select className="select" value={source} onChange={(e) => { setSource(e.target.value); setFindings(null); }} aria-label="日志来源" style={{ maxWidth: 300 }}>
          <option value="live">实时日志{running ? "（运行中）" : "（最近一次启动）"}</option>
          {(files.data ?? []).map((f) => (
            <option key={f.relPath} value={f.relPath} disabled={f.relPath.endsWith(".gz")}>
              {f.relPath} · {formatBytes(f.sizeBytes)} · {relativeTime(f.modified)}
            </option>
          ))}
        </select>
        <SearchInput value={search} onChange={setSearch} placeholder="搜索日志" />
        <label className="check small"><Switch checked={onlyProblems} onChange={setOnlyProblems} label="只看警告和错误" /> 仅警告/错误</label>
        <label className="check small"><Switch checked={follow} onChange={setFollow} label="自动滚动" /> 跟随</label>
        <Button busy={busy} disabled={!lines.length} onClick={analyze}><Stethoscope size={15} /> 分析</Button>
        <Button onClick={exportBundle}><FileDown size={15} /> 导出诊断包</Button>
      </div>
      {findings && (
        <div className="col" style={{ gap: 8, marginBottom: 10 }}>
          {findings.length === 0 ? <Notice kind="info">没有匹配已知问题特征的日志行。</Notice> : findings.map((f) => (
            <Notice key={f.id} kind={f.confidence === "high" ? "danger" : "warn"} title={`${f.title}（${f.confidence === "high" ? "依据明确" : "可能原因"}）`}>
              {f.suggestion}
              <pre className="mono selectable" style={{ whiteSpace: "pre-wrap", margin: "6px 0 0" }}>{f.evidence}</pre>
            </Notice>
          ))}
        </div>
      )}
      {source !== "live" && file.isPending ? <Spinner label="正在读取日志" /> : source !== "live" && file.error ? <ErrorState error={file.error} onRetry={() => file.refetch()} /> : source === "live" && liveError ? <ErrorState error={liveError} /> : lines.length === 0 ? (
        <div className="panel"><Empty title="暂无日志">{source === "live" ? "启动游戏后，日志会实时显示在这里。" : "该文件为空。"}</Empty></div>
      ) : filtered.length === 0 ? (
        <div className="panel"><Empty title="没有匹配的日志" action={<Button onClick={() => { setSearch(""); setOnlyProblems(false); }}>清除筛选</Button>}>试试其他关键词，或关闭“仅警告/错误”。</Empty></div>
      ) : (
        <div ref={parent} className="log-view" tabIndex={0} aria-label="日志内容" onKeyDown={(e) => { if (["ArrowUp", "PageUp", "Home"].includes(e.key)) setFollow(false); }} style={{ height: "calc(100vh - 290px)", minHeight: 240 }} onWheel={() => setFollow(false)}>
          <div style={{ height: virt.getTotalSize(), position: "relative" }}>
            {virt.getVirtualItems().map((v) => {
              const l = filtered[v.index];
              return (
                <div key={v.key} data-index={v.index} ref={virt.measureElement} className={`log-line ${l.level}`} style={{ position: "absolute", top: 0, left: 0, right: 0, transform: `translateY(${v.start}px)` }}>
                  {highlight(l.text)}
                </div>
              );
            })}
          </div>
        </div>
      )}
      <p className="hint" style={{ marginTop: 6 }}>{filtered.length} / {lines.length} 行。令牌等敏感信息已在显示和导出时脱敏。</p>
    </div>
  );
}
