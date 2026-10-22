import { useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { RefreshCw } from "lucide-react";
import { api, type VersionEntry } from "../lib/api";
import { isoDate } from "../lib/format";
import { Button, ErrorState, SearchInput, Spinner } from "./ui";

const kinds = [
  { id: "release", label: "正式版" },
  { id: "snapshot", label: "快照" },
  { id: "old", label: "远古版本" },
];

export function useVersionList() {
  return useQuery({ queryKey: ["versions"], queryFn: () => api.listVersions(false), staleTime: 5 * 60_000 });
}

/** Searchable, virtualized Minecraft version list with type filters. */
export function VersionPicker({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const q = useVersionList();
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState("release");
  const parent = useRef<HTMLDivElement>(null);
  const list: VersionEntry[] = useMemo(() => {
    const all = q.data?.versions ?? [];
    const s = search.trim().toLowerCase();
    const matches = all.filter((v) => {
      const k = v.kind === "old_beta" || v.kind === "old_alpha" ? "old" : v.kind;
      return k === kind && (!s || v.id.toLowerCase().includes(s));
    });
    // An exact match goes first: "1.21.1" must not be listed below 1.21.11 / 1.21.10.
    const exact = matches.findIndex((v) => v.id.toLowerCase() === s);
    return exact > 0 ? [matches[exact], ...matches.slice(0, exact), ...matches.slice(exact + 1)] : matches;
  }, [q.data, search, kind]);
  const virt = useVirtualizer({ count: list.length, getScrollElement: () => parent.current, estimateSize: () => 36, overscan: 8 });

  if (q.isLoading) return <Spinner label="正在获取官方版本列表" />;
  if (q.error) return <ErrorState error={q.error} onRetry={() => q.refetch()} title="无法获取版本列表" />;

  return (
    <div className="col" style={{ gap: 8 }}>
      <div className="row">
        <SearchInput value={search} onChange={setSearch} placeholder="搜索版本，例如 1.20.1" />
        <div className="btn-group">
          {kinds.map((k) => (
            <button key={k.id} className={`btn btn-sm ${kind === k.id ? "active" : ""}`} onClick={() => setKind(k.id)}>
              {k.label}
            </button>
          ))}
        </div>
        <Button size="sm" icon variant="ghost" title="刷新版本列表" onClick={() => api.listVersions(true).then(() => q.refetch())}>
          <RefreshCw size={14} />
        </Button>
      </div>
      <div ref={parent} className="list" style={{ height: 230, overflow: "auto" }} role="listbox" aria-label="Minecraft 版本">
        {list.length === 0 ? (
          <div className="empty small">没有匹配的版本</div>
        ) : (
          <div style={{ height: virt.getTotalSize(), position: "relative" }}>
            {virt.getVirtualItems().map((r) => {
              const v = list[r.index];
              const sel = v.id === value;
              return (
                <div
                  key={v.id}
                  role="option"
                  aria-selected={sel}
                  tabIndex={0}
                  className={`list-row clickable ${sel ? "selected" : ""}`}
                  style={{ position: "absolute", top: 0, left: 0, right: 0, height: r.size, transform: `translateY(${r.start}px)`, minHeight: 0, padding: "0 12px" }}
                  onClick={() => onChange(v.id)}
                  onKeyDown={(e) => e.key === "Enter" && onChange(v.id)}
                >
                  <span className="grow">{v.id}</span>
                  {v.id === q.data?.latestRelease && <span className="badge accent">最新</span>}
                  {v.installed && <span className="badge">已下载</span>}
                  <span className="small muted">{isoDate(v.releaseTime)}</span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
