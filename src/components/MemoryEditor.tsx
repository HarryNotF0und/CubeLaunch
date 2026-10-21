import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type MemorySettings } from "../lib/api";
import { useDebounced } from "../lib/hooks";
import { Notice, Slider } from "./ui";

/** Max memory slider + exact input; initial heap only in advanced mode. */
export function MemoryEditor({ value, onChange, instanceId, advanced }: { value: MemorySettings; onChange: (m: MemorySettings) => void; instanceId?: string; advanced: boolean }) {
  const info = useQuery({ queryKey: ["memory", instanceId ?? ""], queryFn: () => api.memoryInfo(instanceId) });
  const [text, setText] = useState(String(value.maxMb));
  useEffect(() => setText(String(value.maxMb)), [value.maxMb]);
  const deb = useDebounced(value, 250);
  const warnings = useQuery({ queryKey: ["memwarn", deb.maxMb, deb.minMb], queryFn: () => api.memoryWarnings(deb.maxMb, deb.minMb) });
  const total = info.data?.totalMb ?? 16384;
  const max = Math.max(1024, Math.floor(total / 512) * 512);
  return (
    <div className="col" style={{ gap: 10 }}>
      <div className="row">
        <Slider value={Math.min(value.maxMb, max)} min={512} max={max} step={256} label="最大内存" onChange={(v) => onChange({ ...value, maxMb: v })} />
        <input
          className={`input ${Number(text) < 512 ? "invalid" : ""}`}
          style={{ width: 96 }}
          inputMode="numeric"
          value={text}
          aria-label="最大内存（MB）"
          onChange={(e) => {
            setText(e.target.value.replace(/\D/g, ""));
            const n = Number(e.target.value);
            if (n >= 512) onChange({ ...value, maxMb: n });
          }}
        />
        <span className="small muted">MB</span>
      </div>
      {info.data && (
        <p className="hint">
          物理内存 {(info.data.totalMb / 1024).toFixed(1)} GB，当前可用 {(info.data.availableMb / 1024).toFixed(1)} GB。推荐 {info.data.recommendedMb} MB，
          建议不超过 {info.data.maxSafeMb} MB，为系统和其他程序留出余量。
        </p>
      )}
      {advanced && (
        <div className="row">
          <span className="label" style={{ width: 120 }}>初始内存 -Xms</span>
          <input
            className="input"
            style={{ width: 96 }}
            inputMode="numeric"
            placeholder="不设置"
            value={value.minMb ?? ""}
            onChange={(e) => {
              const n = e.target.value.replace(/\D/g, "");
              onChange({ ...value, minMb: n ? Number(n) : null });
            }}
          />
          <span className="small muted">MB（留空由 Java 决定）</span>
        </div>
      )}
      {warnings.data?.map((w) => <Notice key={w} kind="warn">{w}</Notice>)}
    </div>
  );
}
