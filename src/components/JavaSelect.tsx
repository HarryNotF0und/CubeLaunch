import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { RefreshCw } from "lucide-react";
import { api } from "../lib/api";
import { useAction } from "../lib/hooks";
import { Button } from "./ui";

/** Choose "automatic" or a specific Java (detected or browsed). */
export function JavaSelect({ value, onChange }: { value: string | null; onChange: (path: string | null) => void }) {
  const q = useQuery({ queryKey: ["java"], queryFn: () => api.listJava(false) });
  const qc = useQueryClient();
  const { run, busy } = useAction();
  const list = q.data ?? [];
  const custom = value && !list.some((j) => j.path === value);
  async function browse() {
    const p = await openDialog({ multiple: false, filters: [{ name: "Java", extensions: navigator.userAgent.includes("Windows") ? ["exe"] : ["*"] }] });
    if (typeof p !== "string") return;
    const j = await run(() => api.probeJava(p));
    if (j) onChange(j.path);
  }
  return (
    <div className="row">
      <select className="select grow" value={value ?? ""} onChange={(e) => onChange(e.target.value || null)} aria-label="Java">
        <option value="">自动选择（推荐）</option>
        {list.map((j) => (
          <option key={j.path} value={j.path}>
            Java {j.major}（{j.version}，{j.arch}{j.source === "managed" ? "，启动器管理" : ""}）— {j.path}
          </option>
        ))}
        {custom && <option value={value!}>{value}</option>}
      </select>
      <Button onClick={browse} busy={busy}>浏览…</Button>
      <Button icon variant="ghost" title="重新检测" aria-label="重新检测" onClick={() => run(async () => { await api.listJava(true); qc.invalidateQueries({ queryKey: ["java"] }); })}>
        <RefreshCw size={14} />
      </Button>
    </div>
  );
}
