import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { save } from "@tauri-apps/plugin-dialog";
import { api, type Instance } from "../lib/api";
import { useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { formatBytes } from "../lib/format";
import { Button, Dialog, Notice, Spinner, builtinIconNames, builtinIconColor } from "../components/ui";
import { open as openDialog } from "@tauri-apps/plugin-dialog";

export function RenameDialog({ inst, onClose }: { inst: Instance; onClose: () => void }) {
  const [name, setName] = useState(inst.name);
  const [group, setGroup] = useState(inst.group ?? "");
  const [icon, setIcon] = useState(inst.icon ?? "");
  const { busy, run } = useAction();
  const qc = useQueryClient();
  async function submit() {
    const ok = await run(async () => {
      await api.updateInstance(inst.id, { name: name.trim(), group, icon: icon === "custom" ? "custom" : icon });
      return true;
    });
    if (ok) {
      qc.invalidateQueries({ queryKey: ["instances"] });
      onClose();
    }
  }
  async function pickIcon() {
    const p = await openDialog({ multiple: false, filters: [{ name: "PNG 图片", extensions: ["png"] }] });
    if (typeof p === "string") {
      await run(() => api.setInstanceIcon(inst.id, p));
      setIcon("custom");
      qc.invalidateQueries({ queryKey: ["instances"] });
      qc.invalidateQueries({ queryKey: ["icon", inst.id] });
    }
  }
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="重命名与分组"
      description="重命名不会移动实例文件夹，现有存档和配置保持不变。"
      footer={<><Button onClick={onClose}>取消</Button><Button variant="primary" busy={busy} disabledReason={!name.trim() ? "名称不能为空" : null} onClick={submit}>保存</Button></>}
    >
      <div className="field"><label>名称</label><input className="input" value={name} maxLength={64} onChange={(e) => setName(e.target.value)} autoFocus /></div>
      <div className="field"><label>分组</label><input className="input" value={group} onChange={(e) => setGroup(e.target.value)} placeholder="留空表示不分组" /></div>
      <div className="field" style={{ marginBottom: 0 }}>
        <label>图标</label>
        <div className="row row-wrap">
          <button className={`btn btn-sm ${!icon ? "active" : ""}`} onClick={() => setIcon("")}>自动</button>
          {builtinIconNames.map((n) => (
            <button key={n} className="btn btn-sm btn-icon" title={n} aria-pressed={icon === n} onClick={() => setIcon(n)} style={{ background: builtinIconColor[n], outline: icon === n ? "2px solid var(--focus)" : undefined }} />
          ))}
          <Button size="sm" onClick={pickIcon}>选择图片…</Button>
        </div>
      </div>
    </Dialog>
  );
}

export function CopyInstanceDialog({ inst, onClose }: { inst: Instance; onClose: () => void }) {
  const [name, setName] = useState(`${inst.name} 副本`);
  const [saves, setSaves] = useState(false);
  const [shots, setShots] = useState(false);
  const { busy, run } = useAction();
  const qc = useQueryClient();
  const preview = useQuery({ queryKey: ["delete-preview", inst.id], queryFn: () => api.deletePreview(inst.id) });
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="复制实例"
      description="复制模组、配置、资源包、光影包和选项。共享的游戏本体与依赖库不会重复占用空间。"
      footer={<><Button onClick={onClose}>取消</Button><Button variant="primary" busy={busy} disabledReason={!name.trim() ? "请填写名称" : null} onClick={async () => {
        const r = await run(() => api.copyInstance(inst.id, { name, includeSaves: saves, includeScreenshots: shots, includeLogs: false }), { success: "已复制实例" });
        if (r) { qc.invalidateQueries({ queryKey: ["instances"] }); onClose(); }
      }}>复制</Button></>}
    >
      <div className="field"><label>新实例名称</label><input className="input" value={name} onChange={(e) => setName(e.target.value)} autoFocus /></div>
      <div className="col">
        <label className="check"><input type="checkbox" checked={saves} onChange={(e) => setSaves(e.target.checked)} /> 包含存档{preview.data ? `（${preview.data.saves} 个）` : ""}</label>
        <label className="check"><input type="checkbox" checked={shots} onChange={(e) => setShots(e.target.checked)} /> 包含截图{preview.data ? `（${preview.data.screenshots} 张）` : ""}</label>
        <p className="hint">日志和崩溃报告不会被复制。</p>
      </div>
    </Dialog>
  );
}

export function DeleteInstanceDialog({ inst, onClose }: { inst: Instance; onClose: () => void }) {
  const preview = useQuery({ queryKey: ["delete-preview", inst.id], queryFn: () => api.deletePreview(inst.id) });
  const [confirm, setConfirm] = useState("");
  const { busy, run } = useAction();
  const qc = useQueryClient();
  const navigate = useApp((s) => s.navigate);
  const running = useApp((s) => s.running[inst.id]);
  const p = preview.data;
  const needType = p && p.saves > 0;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`删除“${inst.name}”`}
      footer={<><Button onClick={onClose}>取消</Button><Button variant="danger-solid" busy={busy}
        disabledReason={running ? "游戏正在运行" : needType && confirm !== inst.name ? "请输入实例名称确认" : null}
        onClick={async () => {
          const ok = await run(async () => { await api.deleteInstance(inst.id); return true; }, { success: "实例已删除" });
          if (ok) { qc.invalidateQueries({ queryKey: ["instances"] }); navigate({ page: "instances" }); onClose(); }
        }}>永久删除</Button></>}
    >
      {!p ? <Spinner /> : (
        <div className="col" style={{ gap: 12 }}>
          <Notice kind="danger" title="此操作无法撤销">
            将删除该实例文件夹中的全部内容（{formatBytes(p.sizeBytes)}）：{p.mods} 个模组、{p.saves} 个存档、{p.screenshots} 张截图、{p.backups} 个备份。
          </Notice>
          <p className="small subtle selectable">位置：{p.path}</p>
          <p className="small subtle">不会删除：共享的游戏本体、依赖库、资源文件和 Java，以及其他实例。</p>
          {needType && (
            <div className="field" style={{ marginBottom: 0 }}>
              <label>该实例包含存档。请输入实例名称“{inst.name}”以确认</label>
              <input className="input" value={confirm} onChange={(e) => setConfirm(e.target.value)} />
            </div>
          )}
        </div>
      )}
    </Dialog>
  );
}

export function ExportInstanceDialog({ inst, onClose }: { inst: Instance; onClose: () => void }) {
  const [format, setFormat] = useState<"cubelaunch" | "mrpack">("mrpack");
  const [saves, setSaves] = useState(false);
  const [version, setVersion] = useState("1.0.0");
  const [include, setInclude] = useState<string[]>(["config", "resourcepacks", "shaderpacks", "options.txt", "mods"]);
  const { busy, run } = useAction();
  useEffect(() => { if (inst.loader === "vanilla") setFormat("cubelaunch"); }, [inst.loader]);
  const toggle = (k: string) => setInclude((x) => (x.includes(k) ? x.filter((y) => y !== k) : [...x, k]));
  async function doExport() {
    const ext = format === "mrpack" ? "mrpack" : "zip";
    const dest = await save({ defaultPath: `${inst.name}.${ext}`, filters: [{ name: ext, extensions: [ext] }] });
    if (!dest) return;
    const ok = await run(async () => {
      if (format === "mrpack") {
        const n = await api.exportMrpack(inst.id, dest, { name: inst.name, version, include: saves ? [...include, "saves"] : include });
        return `已导出 .mrpack（${n} 个文件以下载链接引用）`;
      }
      await api.exportInstance(inst.id, dest, { name: inst.name, includeSaves: saves, includeScreenshots: false, includeLogs: false });
      return "已导出实例";
    });
    if (ok) {
      useApp.getState().toast({ kind: "success", title: ok, detail: dest });
      onClose();
    }
  }
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="导出实例"
      footer={<><Button onClick={onClose}>取消</Button><Button variant="primary" busy={busy} onClick={doExport}>选择位置并导出</Button></>}>
      <div className="field">
        <label>格式</label>
        <div className="btn-group">
          <button className={`btn ${format === "mrpack" ? "active" : ""}`} onClick={() => setFormat("mrpack")}>Modrinth 整合包 (.mrpack)</button>
          <button className={`btn ${format === "cubelaunch" ? "active" : ""}`} onClick={() => setFormat("cubelaunch")}>CubeLaunch 实例 (.zip)</button>
        </div>
        <p className="hint">{format === "mrpack" ? "从 Modrinth 识别的文件以链接引用，其他选中的文件作为覆盖文件打包。可在其他启动器导入。" : "完整打包实例目录与设置，用于备份或在 CubeLaunch 之间迁移。"}</p>
      </div>
      {format === "mrpack" && (
        <>
          <div className="field"><label>整合包版本号</label><input className="input" value={version} onChange={(e) => setVersion(e.target.value)} /></div>
          <div className="field">
            <label>包含的内容</label>
            {["mods", "config", "resourcepacks", "shaderpacks", "options.txt"].map((k) => (
              <label key={k} className="check"><input type="checkbox" checked={include.includes(k)} onChange={() => toggle(k)} /> {k}</label>
            ))}
          </div>
        </>
      )}
      <label className="check"><input type="checkbox" checked={saves} onChange={(e) => setSaves(e.target.checked)} /> 包含存档（可能很大）</label>
      <p className="hint" style={{ marginTop: 8 }}>截图、日志、崩溃报告和启动器中的 Java 路径不会被导出。</p>
    </Dialog>
  );
}
