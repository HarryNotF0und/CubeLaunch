import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../lib/api";
import { useAction, useInstances } from "../lib/hooks";
import { useApp } from "../lib/store";
import { kindName } from "../lib/format";
import { Button, Dialog, Spinner } from "../components/ui";
import { FileImport } from "./ImportDialog";

/** Handles files dropped anywhere on the window: mods / packs go to a chosen
 *  instance; modpacks and instance archives open the import flow. */
export function DropHandler({ paths, onClose }: { paths: string[]; onClose: () => void }) {
  const [kinds, setKinds] = useState<Record<string, string> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const instances = useInstances();
  const route = useApp((s) => s.route);
  const target = useApp((s) => s.targetInstance);
  const [inst, setInst] = useState<string>(route.page === "instance" && route.instanceId ? route.instanceId : target ?? "");
  const { busy, run } = useAction();
  const qc = useQueryClient();

  useEffect(() => {
    (async () => {
      const out: Record<string, string> = {};
      for (const p of paths) {
        try {
          out[p] = await api.classifyFile(p);
        } catch {
          out[p] = "unknown";
        }
      }
      setKinds(out);
    })();
  }, [paths]);

  if (!kinds) return <Dialog open onOpenChange={(o) => !o && onClose()} title="正在识别文件"><Spinner /></Dialog>;

  const packs = Object.entries(kinds).filter(([, k]) => k === "modpack" || k === "instance");
  if (packs.length > 0) {
    return (
      <Dialog open onOpenChange={(o) => !o && onClose()} wide title="导入整合包">
        <FileImport initialPath={packs[0][0]} onDone={onClose} />
      </Dialog>
    );
  }
  const items = Object.entries(kinds).filter(([, k]) => ["mod", "resourcepack", "shader"].includes(k));
  const unknown = Object.entries(kinds).filter(([, k]) => k === "unknown");
  const name = (p: string) => p.split(/[\\/]/).pop();

  async function install() {
    setError(null);
    const ok = await run(async () => {
      for (const k of ["mod", "resourcepack", "shader"]) {
        const ps = items.filter(([, kk]) => kk === k).map(([p]) => p);
        if (ps.length) await api.importFiles(inst, k, ps);
      }
      return true;
    }, { success: `已导入 ${items.length} 个文件` });
    if (ok) {
      qc.invalidateQueries({ queryKey: ["content"] });
      onClose();
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="安装拖入的文件"
      footer={<><Button onClick={onClose}>取消</Button><Button variant="primary" busy={busy} disabledReason={!inst ? "请选择目标实例" : items.length === 0 ? "没有可安装的文件" : null} onClick={install}>安装</Button></>}
    >
      <div className="field">
        <label>安装到实例</label>
        <select className="select" value={inst} onChange={(e) => setInst(e.target.value)}>
          <option value="">请选择…</option>
          {(instances.data ?? []).map((i) => <option key={i.id} value={i.id}>{i.name}（{i.mcVersion}）</option>)}
        </select>
      </div>
      <div className="list">
        {items.map(([p, k]) => <div key={p} className="list-row"><span className="grow ellipsis">{name(p)}</span><span className="badge">{kindName[k]}</span></div>)}
        {unknown.map(([p]) => <div key={p} className="list-row"><span className="grow ellipsis muted">{name(p)}</span><span className="badge warn">无法识别，已跳过</span></div>)}
      </div>
      <p className="hint" style={{ marginTop: 8 }}>手动添加的文件会显示为“本地文件”，可在实例中通过 Modrinth 哈希识别。</p>
      {error && <p className="error-text">{error}</p>}
    </Dialog>
  );
}
