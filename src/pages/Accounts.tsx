import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { CheckCircle2, Copy, LogIn, RefreshCw, Trash2, UserPlus, UserRound } from "lucide-react";
import { api, type Account, type AppError, type DeviceCode } from "../lib/api";
import { useAccounts, useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { writeText } from "../lib/clipboard";
import { relativeTime } from "../lib/format";
import { Button, Confirm, Dialog, Empty, ErrorState, ExtLink, Notice, Spinner } from "../components/ui";

export function AccountsPage() {
  const accounts = useAccounts();
  const { run, busy } = useAction();
  const qc = useQueryClient();
  const settings = useApp((s) => s.settings);
  const navigate = useApp((s) => s.navigate);
  const [offline, setOffline] = useState(false);
  const [msa, setMsa] = useState(false);
  const [remove, setRemove] = useState<Account | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["accounts"] });

  return (
    <div className="page page-narrow">
      <div className="page-header">
        <h1>账户</h1>
        <div className="spacer" />
        <Button onClick={() => setOffline(true)}><UserPlus size={15} /> 离线账户</Button>
        <Button variant="primary" disabledReason={!settings?.msaClientId ? "请先在设置中配置 Microsoft 应用 ID" : null} onClick={() => setMsa(true)}><LogIn size={15} /> Microsoft 登录</Button>
      </div>
      {!settings?.msaClientId && (
        <div style={{ marginBottom: 16 }}>
          <Notice kind="info" title="正版登录需要配置 Microsoft 应用 ID">
            CubeLaunch 不内置任何客户端密钥。请在 Azure 注册一个“个人 Microsoft 账户”可用的公共客户端应用，并按 Mojang 要求申请 Minecraft API 权限，然后把应用（客户端）ID 填入设置。
            <div style={{ marginTop: 6 }}><Button size="sm" onClick={() => navigate({ page: "settings" })}>前往设置</Button></div>
          </Notice>
        </div>
      )}
      {accounts.isLoading ? <Spinner /> : accounts.error ? <ErrorState error={accounts.error} onRetry={() => accounts.refetch()} /> : (accounts.data ?? []).length === 0 ? (
        <div className="panel"><Empty icon={<UserRound size={36} />} title="还没有账户">添加 Microsoft 正版账户，或使用离线账户进行单人游戏。</Empty></div>
      ) : (
        <div className="list">
          {accounts.data!.map((a) => (
            <div key={a.id} className={`list-row ${a.active ? "selected" : ""}`}>
              <div className="inst-icon sm" style={{ background: a.kind === "msa" ? "#2f6fb3" : "#7d8288" }}>{a.username[0]?.toUpperCase()}</div>
              <div className="grow">
                <div className="row"><strong>{a.username}</strong>{a.active && <span className="badge accent"><CheckCircle2 size={12} /> 当前</span>}<span className="badge">{a.kind === "msa" ? "Microsoft" : "离线"}</span></div>
                <div className="small muted selectable">UUID {a.uuid}{a.kind === "msa" && a.expiresAt ? ` · 会话${a.expiresAt * 1000 > Date.now() ? "有效" : "已过期，启动时自动刷新"}` : ""} · 添加于 {relativeTime(a.createdAt)}</div>
              </div>
              {!a.active && <Button size="sm" busy={busy} onClick={async () => { await run(() => api.setActiveAccount(a.id)); refresh(); }}>切换</Button>}
              {a.kind === "msa" && <Button size="sm" variant="ghost" busy={busy} onClick={async () => { await run(() => api.refreshAccount(a.id), { success: "已刷新登录状态" }); refresh(); }}><RefreshCw size={14} /> 刷新</Button>}
              <Button size="sm" variant="ghost" icon aria-label="退出登录" onClick={() => setRemove(a)}><Trash2 size={14} /></Button>
            </div>
          ))}
        </div>
      )}
      <p className="hint" style={{ marginTop: 12 }}>登录令牌保存在系统凭据管理器中，不会写入配置文件或日志。离线账户只能用于单人游戏和离线模式服务器。</p>
      {offline && <OfflineDialog onClose={() => { setOffline(false); refresh(); }} />}
      {msa && <MsaDialog onClose={() => { setMsa(false); refresh(); }} />}
      <Confirm open={!!remove} onOpenChange={(o) => !o && setRemove(null)} danger title={`移除账户 ${remove?.username}？`} confirmLabel="移除" busy={busy}
        onConfirm={async () => { await run(() => api.removeAccount(remove!.id)); setRemove(null); refresh(); }}>
        <p className="subtle">{remove?.kind === "msa" ? "将从本机删除该账户保存的登录凭据。" : "只会删除离线账户记录。"}存档不受影响。</p>
      </Confirm>
    </div>
  );
}

function OfflineDialog({ onClose }: { onClose: () => void }) {
  const [name, setName] = useState("");
  const { run, busy } = useAction();
  const valid = /^[A-Za-z0-9_]{3,16}$/.test(name);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="添加离线账户"
      footer={<><Button onClick={onClose}>取消</Button><Button variant="primary" busy={busy} disabledReason={!valid ? "用户名需为 3–16 位字母、数字或下划线" : null}
        onClick={async () => { const a = await run(() => api.addOfflineAccount(name)); if (a) onClose(); }}>添加</Button></>}>
      <div className="field" style={{ marginBottom: 0 }}>
        <label>用户名</label>
        <input className={`input ${name && !valid ? "invalid" : ""}`} value={name} onChange={(e) => setName(e.target.value)} autoFocus maxLength={16} />
        <span className="hint">UUID 将按原版服务器的离线规则生成，同名账户在不同电脑上一致。</span>
      </div>
    </Dialog>
  );
}

function MsaDialog({ onClose }: { onClose: () => void }) {
  const [code, setCode] = useState<DeviceCode | null>(null);
  const [state, setState] = useState<"starting" | "waiting" | "verifying" | "success" | "error">("starting");
  const [error, setError] = useState<AppError | null>(null);
  useEffect(() => {
    let done = false;
    const un = listen<{ state: string; error?: AppError; account?: Account }>("auth://status", (e) => {
      if (e.payload.state === "verifying") setState("verifying");
      else if (e.payload.state === "success") { setState("success"); done = true; }
      else if (e.payload.state === "error") { setState("error"); setError(e.payload.error ?? null); done = true; }
    });
    api.msaLoginStart().then((c) => { setCode(c); setState("waiting"); }).catch((e) => { setState("error"); setError(e); });
    return () => {
      un.then((f) => f());
      if (!done) void api.msaLoginCancel();
    };
  }, []);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Microsoft 登录"
      footer={<Button onClick={onClose}>{state === "success" ? "完成" : "取消"}</Button>}>
      {state === "starting" && <Spinner label="正在向 Microsoft 请求登录代码" />}
      {state === "waiting" && code && (
        <div className="col" style={{ gap: 12 }}>
          <p>在浏览器中打开下面的地址，输入代码并登录你的 Microsoft 账户：</p>
          <div className="row"><ExtLink href={code.verificationUri}>{code.verificationUri}</ExtLink></div>
          <div className="row">
            <span className="mono selectable" style={{ fontSize: 24, letterSpacing: 3, fontWeight: 600 }}>{code.userCode}</span>
            <Button size="sm" onClick={() => writeText(code.userCode)}><Copy size={13} /> 复制代码</Button>
          </div>
          <div className="row subtle small"><span className="spinner" /> 等待你在浏览器中完成登录（{Math.round(code.expiresIn / 60)} 分钟内有效）</div>
        </div>
      )}
      {state === "verifying" && <Spinner label="正在验证 Xbox Live 与 Minecraft 所有权" />}
      {state === "success" && <Notice kind="success" title="登录成功">账户已添加。</Notice>}
      {state === "error" && error && <Notice kind="danger" title="登录失败">{error.message}{error.detail ? <div className="mono" style={{ marginTop: 4 }}>{error.detail}</div> : null}</Notice>}
    </Dialog>
  );
}
