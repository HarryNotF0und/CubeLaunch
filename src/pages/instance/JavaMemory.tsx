import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, RotateCcw } from "lucide-react";
import { api, type Instance, type InstanceSettings } from "../../lib/api";
import { useAction } from "../../lib/hooks";
import { useApp } from "../../lib/store";
import { writeText } from "../../lib/clipboard";
import { Button, Notice, Spinner, Switch } from "../../components/ui";
import { MemoryEditor } from "../../components/MemoryEditor";
import { JavaSelect } from "../../components/JavaSelect";

/** Per-instance overrides. Every field can inherit the global value. */
export function JavaMemoryTab({ inst }: { inst: Instance }) {
  const g = useApp((s) => s.settings);
  const [s, setS] = useState<InstanceSettings>(inst.settings);
  const [advanced, setAdvanced] = useState(!!(inst.settings.jvmArgs || inst.settings.gameArgs || inst.settings.memory?.minMb));
  const { run, busy } = useAction();
  const qc = useQueryClient();
  const preflight = useQuery({ queryKey: ["preflight", inst.id, JSON.stringify(inst.settings)], queryFn: () => api.preflight(inst.id), enabled: inst.installState === "ready" });
  useEffect(() => setS(inst.settings), [inst.settings]);
  const dirty = JSON.stringify(s) !== JSON.stringify(inst.settings);
  if (!g) return <Spinner />;

  async function saveAll() {
    const ok = await run(() => api.updateInstance(inst.id, { settings: s }), { success: "已保存实例设置" });
    if (ok) {
      qc.invalidateQueries({ queryKey: ["instances"] });
      qc.invalidateQueries({ queryKey: ["preflight", inst.id] });
    }
  }

  const Inherit = ({ field, children }: { field: keyof InstanceSettings; children: React.ReactNode }) => {
    const overridden = s[field] !== undefined && s[field] !== null;
    return (
      <div className="row small subtle" style={{ marginBottom: 6 }}>
        <span className="grow">{children}</span>
        {overridden ? (
          <Button size="sm" variant="ghost" onClick={() => setS({ ...s, [field]: null })}><RotateCcw size={13} /> 恢复为全局设置</Button>
        ) : (
          <span className="badge">使用全局设置</span>
        )}
      </div>
    );
  };

  return (
    <div className="page-narrow">
      {preflight.data && (
        <div className="section col" style={{ gap: 8 }}>
          {preflight.data.problems.map(([c, m]) => <Notice key={c} kind={c === "no_account" ? "warn" : "danger"}>{m}</Notice>)}
          {preflight.data.warnings.map((w) => <Notice key={w} kind="warn">{w}</Notice>)}
          {preflight.data.java && (
            <p className="small subtle">
              启动时将使用 Java {preflight.data.java.major}（{preflight.data.java.arch}）：<span className="selectable">{preflight.data.java.path}</span>。
              {preflight.data.javaRequirement && ` 要求：${preflight.data.javaRequirement.reason}`}
            </p>
          )}
        </div>
      )}

      <div className="section">
        <div className="section-title">Java</div>
        <div className="panel panel-pad">
          <Inherit field="javaPath">默认按版本元数据与加载器要求自动选择合适的 Java。</Inherit>
          <JavaSelect value={s.javaPath ?? g.javaPath ?? null} onChange={(p) => setS({ ...s, javaPath: p ?? "" })} />
        </div>
      </div>

      <div className="section">
        <div className="section-title">内存</div>
        <div className="panel panel-pad">
          <Inherit field="memory">{s.memory ? "此实例使用自定义内存。" : g.autoMemory ? "全局为自动分配：按物理内存和模组数量推荐。" : `全局最大内存 ${g.memory.maxMb} MB。`}</Inherit>
          <MemoryEditor value={s.memory ?? g.memory} instanceId={inst.id} advanced={advanced} onChange={(m) => setS({ ...s, memory: m })} />
        </div>
      </div>

      <div className="section">
        <div className="section-title">窗口</div>
        <div className="panel panel-pad">
          <Inherit field="window">游戏窗口大小。</Inherit>
          <div className="row">
            <input className="input" style={{ width: 90 }} inputMode="numeric" aria-label="宽度" value={(s.window ?? g.window).width ?? ""} onChange={(e) => setS({ ...s, window: { ...(s.window ?? g.window), width: Number(e.target.value.replace(/\D/g, "")) || null } })} />
            <span>×</span>
            <input className="input" style={{ width: 90 }} inputMode="numeric" aria-label="高度" value={(s.window ?? g.window).height ?? ""} onChange={(e) => setS({ ...s, window: { ...(s.window ?? g.window), height: Number(e.target.value.replace(/\D/g, "")) || null } })} />
            <span className="grow" />
            <label className="check"><Switch checked={(s.window ?? g.window).fullscreen} onChange={(v) => setS({ ...s, window: { ...(s.window ?? g.window), fullscreen: v } })} label="全屏" /> 全屏</label>
          </div>
        </div>
      </div>

      <div className="row" style={{ marginBottom: 12 }}>
        <label className="check"><Switch checked={advanced} onChange={setAdvanced} label="高级选项" /> 显示高级选项</label>
      </div>
      {advanced && (
        <div className="section">
          <div className="section-title">高级启动参数</div>
          <div className="panel panel-pad">
            <Inherit field="jvmArgs">额外 JVM 参数。留空时使用该版本官方推荐的默认参数。不要在这里设置 -Xmx / -Xms / -cp。</Inherit>
            <textarea className="textarea" rows={2} value={s.jvmArgs ?? g.jvmArgs} onChange={(e) => setS({ ...s, jvmArgs: e.target.value })} placeholder="例如 -XX:+UseG1GC" spellCheck={false} />
            <div style={{ height: 12 }} />
            <Inherit field="gameArgs">额外游戏参数。</Inherit>
            <textarea className="textarea" rows={2} value={s.gameArgs ?? g.gameArgs} onChange={(e) => setS({ ...s, gameArgs: e.target.value })} spellCheck={false} />
          </div>
        </div>
      )}

      <div className="row" style={{ position: "sticky", bottom: 0, background: "var(--bg)", padding: "8px 0" }}>
        <span className="grow small muted">{dirty ? "有未保存的更改" : "设置已保存"}</span>
        <Button disabledReason={!dirty ? "没有更改" : null} onClick={() => setS(inst.settings)}>撤销</Button>
        <Button variant="primary" busy={busy} disabledReason={!dirty ? "没有更改" : null} onClick={saveAll}>保存</Button>
      </div>

      {preflight.data?.commandPreview && (
        <details className="section">
          <summary className="small subtle" style={{ cursor: "pointer" }}>查看最终启动命令（凭据已用占位符替代）</summary>
          <div className="row" style={{ margin: "8px 0" }}>
            <span className="grow small muted">内存：-Xmx{preflight.data.maxMb}m{preflight.data.minMb ? ` -Xms${preflight.data.minMb}m` : ""}</span>
            <Button size="sm" variant="ghost" onClick={() => writeText(preflight.data!.commandPreview!.map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(" "))}><Copy size={13} /> 复制</Button>
          </div>
          <pre className="log-view selectable" style={{ maxHeight: 280, padding: 8, whiteSpace: "pre-wrap" }}>
            {preflight.data.commandPreview.map((a) => (a.length > 400 ? `${a.slice(0, 200)}…（${a.length} 字符）` : a)).join("\n")}
          </pre>
        </details>
      )}
    </div>
  );
}
