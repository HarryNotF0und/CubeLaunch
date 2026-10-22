import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openPath } from "@tauri-apps/plugin-opener";
import { Download, FolderOpen, RotateCcw, Trash2 } from "lucide-react";
import { api, type GlobalSettings } from "../lib/api";
import { useAction, useSystemInfo } from "../lib/hooks";
import { useApp } from "../lib/store";
import { useShallow } from "zustand/react/shallow";
import { languages, setLanguage } from "../lib/i18n";
import { formatBytes } from "../lib/format";
import { Button, Confirm, ExtLink, Notice, Spinner, Switch } from "../components/ui";
import { MemoryEditor } from "../components/MemoryEditor";
import { JavaSelect } from "../components/JavaSelect";

export function SettingsPage() {
  const { settings, setSettings } = useApp(useShallow((s) => ({ settings: s.settings, setSettings: s.setSettings })));
  const [s, setS] = useState<GlobalSettings | null>(settings);
  const [advanced, setAdvanced] = useState(false);
  const [reset, setReset] = useState(false);
  const { run, busy } = useAction();
  const sys = useSystemInfo();
  useEffect(() => setS(settings), [settings]);
  if (!s) return <div className="page"><Spinner /></div>;
  const dirty = JSON.stringify(s) !== JSON.stringify(settings);

  async function save(next = s!) {
    const r = await run(() => api.saveSettings(next), { success: "设置已保存" });
    if (r) {
      setSettings(r);
      setLanguage(r.language);
    }
  }
  // Appearance changes apply immediately.
  const instant = (patch: Partial<GlobalSettings>) => {
    const next = { ...s, ...patch };
    setS(next);
    void save(next);
  };

  return (
    <div className="page page-narrow">
      <div className="page-header">
        <h1>设置</h1>
        <div className="spacer" />
        <Button onClick={() => setReset(true)}><RotateCcw size={14} /> 恢复默认</Button>
      </div>

      <Section title="外观">
        <Row label="主题">
          <div className="btn-group">
            {(["system", "light", "dark"] as const).map((t) => (
              <button key={t} className={`btn ${s.theme === t ? "active" : ""}`} onClick={() => instant({ theme: t })}>{{ system: "跟随系统", light: "浅色", dark: "深色" }[t]}</button>
            ))}
          </div>
        </Row>
        <Row label="语言" hint="简体中文为完整翻译，其他语言为部分翻译。">
          <select className="select" value={s.language} onChange={(e) => instant({ language: e.target.value })}>
            {languages.map((l) => <option key={l.id} value={l.id}>{l.label}</option>)}
          </select>
        </Row>
      </Section>

      <Section title="游戏">
        <Row label="游戏启动后" hint="游戏运行时启动器窗口的行为">
          <select className="select" value={s.launcherVisibility} onChange={(e) => setS({ ...s, launcherVisibility: e.target.value as "keep" })}>
            <option value="minimize">最小化启动器</option>
            <option value="hide">隐藏启动器</option>
            <option value="keep">保持不变</option>
          </select>
        </Row>
        <Row label="游戏退出后恢复启动器窗口"><Switch checked={s.restoreOnExit} onChange={(v) => setS({ ...s, restoreOnExit: v })} /></Row>
        <Row label="启动前备份存档" hint="每个实例可单独覆盖">
          <Switch checked={s.backupBeforeLaunch} onChange={(v) => setS({ ...s, backupBeforeLaunch: v })} />
        </Row>
        <Row label="每个存档保留的备份数">
          <input className="input" style={{ width: 80 }} inputMode="numeric" value={s.maxBackups} onChange={(e) => setS({ ...s, maxBackups: Math.max(1, Math.min(50, Number(e.target.value.replace(/\D/g, "")) || 1)) })} />
        </Row>
        <Row label="默认窗口大小">
          <div className="row">
            <input className="input" style={{ width: 80 }} inputMode="numeric" aria-label="宽度" value={s.window.width ?? ""} onChange={(e) => setS({ ...s, window: { ...s.window, width: Number(e.target.value.replace(/\D/g, "")) || null } })} />
            ×
            <input className="input" style={{ width: 80 }} inputMode="numeric" aria-label="高度" value={s.window.height ?? ""} onChange={(e) => setS({ ...s, window: { ...s.window, height: Number(e.target.value.replace(/\D/g, "")) || null } })} />
            <label className="check small"><Switch checked={s.window.fullscreen} onChange={(v) => setS({ ...s, window: { ...s.window, fullscreen: v } })} /> 全屏</label>
          </div>
        </Row>
      </Section>

      <Section title="Java 与内存（全局默认）">
        <div className="field">
          <label>Java</label>
          <JavaSelect value={s.javaPath ?? null} onChange={(p) => setS({ ...s, javaPath: p })} />
          <span className="hint">自动选择会根据每个版本的官方元数据和加载器要求挑选 Java；找不到合适的 Java 时会自动下载 Mojang 官方提供的运行时。</span>
          <JavaDownload />
        </div>
        <Row label="自动分配内存" hint="按物理内存和实例的模组数量推荐，不会占用大部分系统内存">
          <Switch checked={s.autoMemory} onChange={(v) => setS({ ...s, autoMemory: v })} />
        </Row>
        {!s.autoMemory && (
          <div className="field">
            <label>最大内存</label>
            <MemoryEditor value={s.memory} advanced={advanced} onChange={(m) => setS({ ...s, memory: m })} />
          </div>
        )}
        <label className="check small" style={{ marginBottom: 12 }}><Switch checked={advanced} onChange={setAdvanced} /> 显示高级选项</label>
        {advanced && (
          <>
            <div className="field"><label>额外 JVM 参数</label><textarea className="textarea" rows={2} value={s.jvmArgs} onChange={(e) => setS({ ...s, jvmArgs: e.target.value })} spellCheck={false} placeholder="留空使用各版本官方推荐参数" /></div>
            <div className="field"><label>额外游戏参数</label><textarea className="textarea" rows={2} value={s.gameArgs} onChange={(e) => setS({ ...s, gameArgs: e.target.value })} spellCheck={false} /></div>
          </>
        )}
      </Section>

      <Section title="下载与网络">
        <Row label="同时下载的文件数"><input className="input" style={{ width: 80 }} inputMode="numeric" value={s.download.concurrency} onChange={(e) => setS({ ...s, download: { ...s.download, concurrency: Math.max(1, Math.min(64, Number(e.target.value.replace(/\D/g, "")) || 1)) } })} /></Row>
        <Row label="限速" hint="0 表示不限速"><div className="row"><input className="input" style={{ width: 100 }} inputMode="numeric" value={s.download.speedLimitKbps} onChange={(e) => setS({ ...s, download: { ...s.download, speedLimitKbps: Number(e.target.value.replace(/\D/g, "")) || 0 } })} /><span className="small muted">KB/s</span></div></Row>
        <Row label="失败重试次数"><input className="input" style={{ width: 80 }} inputMode="numeric" value={s.download.retries} onChange={(e) => setS({ ...s, download: { ...s.download, retries: Math.min(10, Number(e.target.value.replace(/\D/g, "")) || 0) } })} /></Row>
        <Row
          label="下载源"
          hint={
            s.download.mirror === "china"
              ? "游戏版本信息与文件、Fabric / Forge / NeoForge、Java 运行时经 BMCLAPI（bmclapi2.bangbang93.com），Modrinth 经 MCIM（mod.mcimirror.top）。两者均为社区维护的第三方镜像；镜像失败时自动改用官方源并暂停使用该镜像 10 分钟。文件仍按版本信息中的哈希校验。Microsoft 登录与 CurseForge 始终直连官方。"
              : "直接连接 Mojang、Fabric、Forge、NeoForge 与 Modrinth 官方服务器。中国大陆网络建议选择镜像。"
          }
        >
          <select className="select" value={s.download.mirror} onChange={(e) => setS({ ...s, download: { ...s.download, mirror: e.target.value } })}>
            <option value="official">官方源</option>
            <option value="china">中国大陆镜像（BMCLAPI + MCIM）</option>
          </select>
        </Row>
        <Row label="代理">
          <div className="row">
            <select className="select" value={s.proxy.mode} onChange={(e) => setS({ ...s, proxy: { ...s.proxy, mode: e.target.value } })}>
              <option value="system">系统 / 环境变量</option>
              <option value="none">不使用代理</option>
              <option value="manual">手动</option>
            </select>
            {s.proxy.mode === "manual" && <input className="input" style={{ width: 240 }} placeholder="http://127.0.0.1:7890" value={s.proxy.url} onChange={(e) => setS({ ...s, proxy: { ...s.proxy, url: e.target.value } })} />}
          </div>
        </Row>
      </Section>

      <Section title="账户与内容平台">
        <div className="field">
          <label>Microsoft 应用（客户端）ID</label>
          <input className="input mono" value={s.msaClientId} onChange={(e) => setS({ ...s, msaClientId: e.target.value.trim() })} placeholder="00000000-0000-0000-0000-000000000000" spellCheck={false} />
          <span className="hint">
            在 <ExtLink href="https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade">Azure 应用注册</ExtLink> 创建应用：支持的账户类型选择“个人 Microsoft 账户”，在“身份验证”中开启“允许公共客户端流”。
            新应用需通过 <ExtLink href="https://aka.ms/mce-reviewappid">Mojang 审核表单</ExtLink> 获得 Minecraft API 权限后才能登录。应用 ID 不是密钥，CubeLaunch 不使用客户端密钥。
          </span>
        </div>
        <CurseForgeKey />
      </Section>

      <CacheSection />

      <Section title="关于">
        {sys.data && (
          <div className="small subtle col selectable" style={{ gap: 4 }}>
            <div>CubeLaunch {sys.data.appVersion} · {sys.data.os} {sys.data.osVersion} · {sys.data.arch}</div>
            <div>数据目录：{sys.data.dataDir}</div>
            <div className="row"><Button size="sm" onClick={() => openPath(sys.data!.dataDir)}><FolderOpen size={13} /> 打开数据目录</Button><Button size="sm" onClick={() => openPath(`${sys.data!.dataDir}/logs`)}>启动器日志</Button></div>
            <div>自动更新：尚未配置更新源与签名密钥，当前版本不会自动更新。</div>
          </div>
        )}
      </Section>

      {dirty && (
        <div className="row" style={{ position: "sticky", bottom: 0, background: "var(--bg)", padding: "10px 0", borderTop: "1px solid var(--border)" }}>
          <span className="grow small subtle">有未保存的更改</span>
          <Button onClick={() => setS(settings)}>撤销</Button>
          <Button variant="primary" busy={busy} onClick={() => save()}>保存</Button>
        </div>
      )}
      <Confirm open={reset} onOpenChange={setReset} title="恢复全部默认设置？" confirmLabel="恢复默认" busy={busy}
        onConfirm={async () => { const r = await run(() => api.resetSettings(), { success: "已恢复默认设置" }); if (r) { setSettings(r); setReset(false); } }}>
        <p className="subtle">实例、账户和下载的文件不受影响；Microsoft 应用 ID 会保留。</p>
      </Confirm>
    </div>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="section">
      <div className="section-title">{title}</div>
      <div className="panel panel-pad">{children}</div>
    </div>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <div className="setting-row">
      <div className="info"><div>{label}</div>{hint && <div className="hint">{hint}</div>}</div>
      {children}
    </div>
  );
}

function JavaDownload() {
  const { run, busy } = useAction();
  return (
    <div className="row small" style={{ marginTop: 4 }}>
      <span className="subtle">手动下载官方运行时：</span>
      {[8, 17, 21, 25].map((m) => (
        <Button key={m} size="sm" busy={busy} onClick={() => run(() => api.installJava(m), { success: `已开始下载 Java ${m}` })}><Download size={12} /> Java {m}</Button>
      ))}
    </div>
  );
}

function CurseForgeKey() {
  const status = useQuery({ queryKey: ["sources"], queryFn: api.contentSources });
  const [key, setKey] = useState("");
  const { run, busy } = useAction();
  const qc = useQueryClient();
  return (
    <div className="field" style={{ marginBottom: 0 }}>
      <label>CurseForge API Key {status.data?.curseforge ? <span className="badge accent">已配置</span> : <span className="badge">未配置</span>}</label>
      <div className="row">
        <input className="input grow mono" type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={status.data?.curseforge ? "已保存在系统凭据管理器中" : "从 console.curseforge.com 获取"} autoComplete="off" />
        <Button busy={busy} disabledReason={!key.trim() ? "请输入 Key" : null} onClick={async () => { await run(() => api.setCurseforgeKey(key), { success: "已保存到系统凭据管理器" }); setKey(""); qc.invalidateQueries({ queryKey: ["sources"] }); }}>保存</Button>
        {status.data?.curseforge && <Button variant="ghost" onClick={async () => { await run(() => api.setCurseforgeKey(null)); qc.invalidateQueries({ queryKey: ["sources"] }); }}>清除</Button>}
      </div>
      <span className="hint">Key 只保存在系统凭据管理器中。也可通过环境变量 CUBELAUNCH_CURSEFORGE_API_KEY 提供。</span>
    </div>
  );
}

function CacheSection() {
  const stats = useQuery({ queryKey: ["cache"], queryFn: api.cacheStats, enabled: false });
  const [confirm, setConfirm] = useState<null | boolean>(null);
  const { run, busy } = useAction();
  const running = Object.keys(useApp((s) => s.running)).length > 0;
  const d = stats.data;
  return (
    <div className="section">
      <div className="section-title">存储与缓存</div>
      <div className="panel panel-pad">
        {!d ? (
          <Button busy={stats.isFetching} onClick={() => stats.refetch()}>统计占用空间</Button>
        ) : (
          <div className="col" style={{ gap: 8 }}>
            <div className="small subtle">
              实例 {formatBytes(d.instancesBytes)} · 依赖库 {formatBytes(d.librariesBytes)} · 资源文件 {formatBytes(d.assetsBytes)} · 游戏版本 {formatBytes(d.versionsBytes)} · Java {formatBytes(d.runtimesBytes)} · 临时文件 {formatBytes(d.tempBytes)}
            </div>
            <div className="small subtle">未被任何实例引用：{d.unreferencedVersions.length} 个版本、{d.unreferencedLibraries} 个库文件，共 {formatBytes(d.unreferencedBytes)}</div>
            <div className="row">
              <Button busy={busy} disabledReason={running ? "游戏运行中" : null} onClick={() => setConfirm(false)}><Trash2 size={14} /> 清理临时文件</Button>
              <Button busy={busy} disabledReason={running ? "游戏运行中" : d.unreferencedBytes === 0 ? "没有未引用的文件" : null} onClick={() => setConfirm(true)}>清理未引用文件</Button>
              <Button variant="ghost" onClick={() => stats.refetch()}>重新统计</Button>
            </div>
          </div>
        )}
        <p className="hint" style={{ marginTop: 8 }}>资源文件（assets）在实例间共享且体积大，不会被自动清理；实例目录和存档永远不会被清理。</p>
      </div>
      <Confirm open={confirm !== null} onOpenChange={(o) => !o && setConfirm(null)} title={confirm ? "清理未引用的版本和库文件？" : "清理临时文件？"} confirmLabel="清理" busy={busy}
        onConfirm={async () => { const n = await run(() => api.cleanCache(!!confirm)); if (n !== undefined) { useApp.getState().toast({ kind: "success", title: `已释放 ${formatBytes(n)}` }); setConfirm(null); stats.refetch(); } }}>
        {confirm ? <Notice kind="warn">清理前会检查所有实例的版本信息，只删除没有被任何实例使用的文件。之后若需要，可通过“修复”重新下载。</Notice> : <p className="subtle">删除下载缓存中的临时文件与加载器安装器。</p>}
      </Confirm>
    </div>
  );
}
