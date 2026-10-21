import { useCallback, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { writeText } from "../../lib/clipboard";
import { CheckCircle2, Copy, Plus, ShieldCheck, Trash2, Wrench } from "lucide-react";
import { api, type Instance, type Loader } from "../../lib/api";
import { useAction } from "../../lib/hooks";
import { useApp } from "../../lib/store";
import { loaderName } from "../../lib/format";
import { Button, Confirm, Dialog, ExtLink, Notice, Spinner } from "../../components/ui";
import { LoaderPicker } from "../../components/LoaderPicker";

export function Overview({ inst }: { inst: Instance }) {
  const { run, busy } = useAction();
  const running = useApp((s) => s.running[inst.id]);
  const [changing, setChanging] = useState(false);
  const [checking, setChecking] = useState(false);
  const integrity = useQuery({ queryKey: ["integrity", inst.id], queryFn: () => api.checkIntegrity(inst.id), enabled: checking });

  return (
    <div className="page-narrow">
      <div className="section">
        <div className="section-title">版本与加载器</div>
        <div className="panel panel-pad">
          <div className="setting-row">
            <div className="info"><div>Minecraft 版本</div><div className="hint">同一版本可以创建多个实例，游戏本体只下载一次</div></div>
            <strong>{inst.mcVersion}</strong>
          </div>
          <div className="setting-row">
            <div className="info"><div>模组加载器</div><div className="hint">Fabric、Forge、NeoForge 互斥，只能选择一个</div></div>
            <span>{loaderName[inst.loader]} {inst.loaderVersion ?? ""}</span>
            <Button size="sm" disabledReason={running ? "游戏运行中" : null} onClick={() => setChanging(true)}>更换</Button>
          </div>
          <OptiFineRow inst={inst} />
          <div className="setting-row">
            <div className="info"><div>游戏文件</div><div className="hint">重新校验并补全游戏本体、依赖库、资源文件和 Java（只下载缺失或损坏的文件）</div></div>
            <Button size="sm" busy={busy} disabledReason={running ? "游戏运行中" : null} onClick={() => run(() => api.repairInstance(inst.id), { success: "已开始校验修复" })}><Wrench size={14} /> 校验并修复</Button>
          </div>
        </div>
      </div>

      <div className="section">
        <div className="row" style={{ marginBottom: 8 }}>
          <div className="section-title grow" style={{ margin: 0 }}>完整性检查</div>
          <Button size="sm" onClick={() => { setChecking(true); integrity.refetch(); }}><ShieldCheck size={14} /> 检查</Button>
        </div>
        {!checking ? (
          <p className="hint">检查游戏文件、模组前置依赖、重复模组和加载器匹配情况。</p>
        ) : integrity.isFetching ? (
          <Spinner label="正在检查" />
        ) : integrity.error ? (
          <Notice kind="danger">{String((integrity.error as { message?: string }).message ?? integrity.error)}</Notice>
        ) : integrity.data && <IntegrityView inst={inst} r={integrity.data} onFixed={() => integrity.refetch()} />}
      </div>

      <Servers inst={inst} />
      {changing && <ChangeLoaderDialog inst={inst} onClose={() => setChanging(false)} />}
    </div>
  );
}

function IntegrityView({ inst, r, onFixed }: { inst: Instance; r: Awaited<ReturnType<typeof api.checkIntegrity>>; onFixed: () => void }) {
  const { run, busy } = useAction();
  const ok = r.filesOk && !r.missingDependencies.length && !r.duplicateMods.length && !r.wrongLoader.length && !r.declaredConflicts.length && !r.manualDownloads.length;
  if (ok) return <Notice kind="success" title="没有发现问题">游戏文件完整；已识别模组的必需前置均已安装。（手动添加且未识别的模组无法检查依赖）</Notice>;
  return (
    <div className="col" style={{ gap: 8 }}>
      {!r.filesOk && <Notice kind="danger" title="游戏文件不完整">{r.filesMessage}</Notice>}
      {r.missingDependencies.length > 0 && (
        <Notice kind="warn" title="缺少前置模组">
          <ul style={{ margin: "4px 0", paddingLeft: 18 }}>{r.missingDependencies.map((m) => <li key={m}>{m}</li>)}</ul>
          <Button size="sm" busy={busy} onClick={async () => { const j = await run(() => api.fixDependencies(inst.id)); if (j !== undefined) { useApp.getState().toast({ kind: "info", title: j ? "已开始安装缺失的前置" : "没有可自动安装的前置" }); onFixed(); } }}>自动安装缺失前置</Button>
        </Notice>
      )}
      {r.declaredConflicts.length > 0 && (
        <Notice kind="warn" title="模组声明的依赖不满足（来自模组文件内的元数据）">
          <ul style={{ margin: "4px 0", paddingLeft: 18 }}>{r.declaredConflicts.map((m) => <li key={m}>{m}</li>)}</ul>
        </Notice>
      )}
      {r.duplicateMods.length > 0 && <Notice kind="warn" title="重复的模组">{r.duplicateMods.join("；")}</Notice>}
      {r.wrongLoader.length > 0 && <Notice kind="warn" title="与当前加载器不匹配的模组">{r.wrongLoader.join("；")}</Notice>}
      {r.manualDownloads.length > 0 && (
        <Notice kind="warn" title="整合包中需要手动下载的文件">
          这些文件的作者不允许第三方启动器下载。请在浏览器中下载后拖入启动器：
          <ul style={{ margin: "4px 0", paddingLeft: 18 }}>
            {r.manualDownloads.map((m) => <li key={m.fileName}>{m.pageUrl ? <ExtLink href={m.pageUrl}>{m.title}</ExtLink> : m.title}（{m.fileName} → {m.folder}）</li>)}
          </ul>
        </Notice>
      )}
    </div>
  );
}

function OptiFineRow({ inst }: { inst: Instance }) {
  const { run, busy } = useAction();
  const qc = useQueryClient();
  const supported = inst.loader === "vanilla" || inst.loader === "forge";
  async function pick() {
    const p = await openDialog({ multiple: false, filters: [{ name: "OptiFine", extensions: ["jar"] }] });
    if (typeof p !== "string") return;
    const msg = await run(() => api.installOptifine(inst.id, p));
    if (msg) {
      useApp.getState().toast({ kind: "success", title: "OptiFine", detail: msg });
      qc.invalidateQueries({ queryKey: ["instances"] });
    }
  }
  return (
    <div className="setting-row">
      <div className="info">
        <div>OptiFine {inst.optifine && <span className="badge">{inst.optifine}</span>}</div>
        <div className="hint">
          {supported
            ? <>OptiFine 只能从官网下载：在 <ExtLink href="https://optifine.net/downloads">optifine.net</ExtLink> 下载与 {inst.mcVersion}{inst.loader === "forge" ? ` 及 Forge ${inst.loaderVersion}` : ""} 匹配的版本，然后选择该文件安装。</>
            : "OptiFine 不支持 Fabric / NeoForge。推荐在“发现”中安装 Sodium + Iris 获得性能优化与光影支持。"}
        </div>
      </div>
      {inst.optifine ? (
        <Button size="sm" variant="danger" busy={busy} onClick={() => run(async () => { await api.uninstallOptifine(inst.id); qc.invalidateQueries({ queryKey: ["instances"] }); })}>移除</Button>
      ) : (
        <Button size="sm" busy={busy} disabledReason={!supported ? "当前加载器不支持 OptiFine" : inst.installState !== "ready" ? "请等待实例安装完成" : null} onClick={pick}>选择文件…</Button>
      )}
    </div>
  );
}

function ChangeLoaderDialog({ inst, onClose }: { inst: Instance; onClose: () => void }) {
  const [loader, setLoader] = useState<Loader>(inst.loader);
  const [lv, setLv] = useState<string | null>(inst.loaderVersion ?? null);
  const { busy, run } = useAction();
  const onChange = useCallback((l: Loader, v: string | null) => { setLoader(l); setLv(v); }, []);
  const switching = loader !== inst.loader;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="更换模组加载器"
      footer={<><Button onClick={onClose}>取消</Button><Button variant="primary" busy={busy}
        disabledReason={loader === inst.loader && lv === inst.loaderVersion ? "没有变化" : loader !== "vanilla" && !lv ? "请选择版本" : null}
        onClick={async () => { const ok = await run(() => api.changeLoader(inst.id, loader, lv), { success: "已备份配置并开始安装新的加载器" }); if (ok) onClose(); }}>备份并更换</Button></>}>
      <LoaderPicker mc={inst.mcVersion} loader={loader} version={lv} onChange={onChange} />
      <div style={{ marginTop: 12 }}>
        <Notice kind="warn" title="兼容性影响">
          {switching
            ? `从 ${loaderName[inst.loader]} 切换到 ${loaderName[loader]} 后，现有模组很可能无法加载（不同加载器的模组互不兼容），需要手动替换。`
            : "升级或降级加载器版本可能导致部分模组不兼容。"}
          更换前会把 mods、config 和 options.txt 备份到实例的 backups 文件夹；安装失败时实例保持可修复状态。
        </Notice>
      </div>
    </Dialog>
  );
}

function Servers({ inst }: { inst: Instance }) {
  const servers = useQuery({ queryKey: ["servers"], queryFn: api.listServers });
  const [name, setName] = useState("");
  const [addr, setAddr] = useState("");
  const [del, setDel] = useState<number | null>(null);
  const { run, busy } = useAction();
  const qc = useQueryClient();
  const list = (servers.data ?? []).filter((s) => !s.instanceId || s.instanceId === inst.id);
  const joinServer = inst.settings.joinServer;
  async function setJoin(address: string | null) {
    await run(() => api.updateInstance(inst.id, { settings: { ...inst.settings, joinServer: address } }), { success: address ? `启动后将自动加入 ${address}` : "已取消自动加入" });
    qc.invalidateQueries({ queryKey: ["instances"] });
  }
  return (
    <div className="section">
      <div className="section-title">收藏的服务器</div>
      <div className="list">
        {list.map((s) => (
          <div key={s.id} className="list-row">
            <div className="grow" style={{ minWidth: 0 }}><div className="ellipsis">{s.name}</div><div className="small muted selectable">{s.address}</div></div>
            {joinServer === s.address ? <span className="badge accent"><CheckCircle2 size={12} /> 启动时加入</span> : null}
            <Button size="sm" variant="ghost" onClick={async () => { await writeText(s.address); useApp.getState().toast({ kind: "success", title: `已复制 ${s.address}` }); }}><Copy size={13} /> 复制地址</Button>
            <Button size="sm" variant="ghost" onClick={() => setJoin(joinServer === s.address ? null : s.address)}>{joinServer === s.address ? "取消自动加入" : "启动时加入"}</Button>
            <Button size="sm" variant="ghost" icon aria-label="删除" onClick={() => setDel(s.id)}><Trash2 size={14} /></Button>
          </div>
        ))}
        <div className="list-row">
          <input className="input" style={{ width: 160 }} placeholder="名称（可选）" value={name} onChange={(e) => setName(e.target.value)} />
          <input className="input grow" placeholder="服务器地址，例如 mc.example.com:25565" value={addr} onChange={(e) => setAddr(e.target.value)} />
          <Button size="sm" busy={busy} disabledReason={!addr.trim() ? "请输入地址" : null} onClick={async () => {
            const ok = await run(async () => { await api.addServer(name, addr, inst.id); return true; });
            if (ok) { setName(""); setAddr(""); qc.invalidateQueries({ queryKey: ["servers"] }); }
          }}><Plus size={14} /> 添加</Button>
        </div>
      </div>
      <Confirm open={del !== null} onOpenChange={(o) => !o && setDel(null)} title="删除服务器收藏？" danger confirmLabel="删除"
        onConfirm={async () => { await run(() => api.removeServer(del!)); setDel(null); qc.invalidateQueries({ queryKey: ["servers"] }); }} />
    </div>
  );
}
