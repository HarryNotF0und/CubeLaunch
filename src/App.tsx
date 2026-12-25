import { lazy, Suspense, useEffect, useState } from "react";
import { Boxes, Compass, Download, Home as HomeIcon, Settings as SettingsIcon, UserRound, X, Gamepad2 } from "lucide-react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, type Instance } from "./lib/api";
import { useApp, type Page } from "./lib/store";
import { useShallow } from "zustand/react/shallow";
import { useAccounts, useBackendEvents, useInstances, useTheme } from "./lib/hooks";
import { setLanguage, t, useLanguage } from "./lib/i18n";
import { Button, Dialog, Notice, Spinner } from "./components/ui";
import { HomePage } from "./pages/Home";
const InstancesPage = lazy(() => import("./pages/Instances").then((m) => ({ default: m.InstancesPage })));
const InstanceDetail = lazy(() => import("./pages/InstanceDetail").then((m) => ({ default: m.InstanceDetail })));
const DiscoverPage = lazy(() => import("./pages/Discover").then((m) => ({ default: m.DiscoverPage })));
const DownloadsPage = lazy(() => import("./pages/Downloads").then((m) => ({ default: m.DownloadsPage })));
const AccountsPage = lazy(() => import("./pages/Accounts").then((m) => ({ default: m.AccountsPage })));
const SettingsPage = lazy(() => import("./pages/Settings").then((m) => ({ default: m.SettingsPage })));
const DropHandler = lazy(() => import("./dialogs/DropHandler").then((m) => ({ default: m.DropHandler })));

const nav: { page: Page; label: string; icon: typeof HomeIcon }[] = [
  { page: "home", label: "主页", icon: HomeIcon },
  { page: "instances", label: "实例库", icon: Boxes },
  { page: "discover", label: "发现内容", icon: Compass },
  { page: "downloads", label: "下载任务", icon: Download },
  { page: "accounts", label: "账户", icon: UserRound },
  { page: "settings", label: "设置", icon: SettingsIcon },
];

export default function App() {
  useLanguage();
  useBackendEvents();
  // Narrow subscriptions: job progress arrives every 400 ms during downloads and
  // must not re-render the whole app tree.
  const route = useApp((s) => s.route);
  const navigate = useApp((s) => s.navigate);
  const settings = useApp((s) => s.settings);
  const setSettings = useApp((s) => s.setSettings);
  const activeJobs = useApp((s) => s.activeJobs.length);
  const runningCount = useApp((s) => Object.keys(s.running).length);
  useTheme(settings?.theme);
  const accounts = useAccounts();
  const activeAccount = accounts.data?.find((a) => a.active);
  const [dropped, setDropped] = useState<string[] | null>(null);
  const [dragging, setDragging] = useState(false);
  const instances = useInstances();

  useEffect(() => {
    api.getSettings().then((s) => {
      setSettings(s);
      setLanguage(s.language);
      if (s.selectedInstance) useApp.getState().setTargetInstance(s.selectedInstance);
    });
  }, [setSettings]);

  // Global drag & drop of mods / packs / modpacks
  useEffect(() => {
    const p = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "enter" || e.payload.type === "over") setDragging(true);
      else if (e.payload.type === "leave") setDragging(false);
      else if (e.payload.type === "drop") {
        setDragging(false);
        if (e.payload.paths.length) setDropped(e.payload.paths);
      }
    });
    return () => {
      p.then((f) => f());
    };
  }, []);

  // keyboard: Ctrl+1..6 switch pages
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.key >= "1" && e.key <= "6") {
        navigate({ page: nav[Number(e.key) - 1].page });
        e.preventDefault();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate]);

  const page = (() => {
    switch (route.page) {
      case "home":
        return <HomePage />;
      case "instances":
        return <InstancesPage />;
      case "instance":
        return <InstanceDetail id={route.instanceId!} tab={route.tab} />;
      case "discover":
        return <DiscoverPage />;
      case "downloads":
        return <DownloadsPage />;
      case "accounts":
        return <AccountsPage />;
      case "settings":
        return <SettingsPage />;
    }
  })();

  const currentPage = route.page === "instance" ? "instances" : route.page;

  return (
    <div className="app">
      <nav className="sidebar" aria-label="主导航">
        <div className="brand">
          <img className="brand-mark" src="./logo.svg" alt="" />
          <span>CubeLaunch</span>
        </div>
        {nav.filter((n) => n.page !== "accounts").map((n) => (
          <button key={n.page} className={`nav-item ${currentPage === n.page ? "active" : ""}`} onClick={() => navigate({ page: n.page })} aria-current={currentPage === n.page ? "page" : undefined} aria-label={t(n.label)} title={t(n.label)}>
            <n.icon size={17} />
            <span className="label-text">{t(n.label)}</span>
            {n.page === "downloads" && activeJobs > 0 && <span className="count">{activeJobs}</span>}
          </button>
        ))}
        <div className="sidebar-foot">
          {runningCount > 0 && (
            <div className="row small" style={{ color: "var(--accent)", marginBottom: 8 }}>
              <Gamepad2 size={14} />
              <span className="label-text">{runningCount} 个游戏运行中</span>
            </div>
          )}
          <button className={`nav-item profile ${currentPage === "accounts" ? "active" : ""}`} aria-current={currentPage === "accounts" ? "page" : undefined} aria-label={t("账户")} onClick={() => navigate({ page: "accounts" })} title={t("账户")}>
            <span className="profile-icon"><UserRound size={16} /></span>
            <span className="label-text ellipsis">{activeAccount?.username ?? "添加账户"}<small>{activeAccount ? (activeAccount.kind === "msa" ? "Microsoft" : "离线账户") : "未登录"}</small></span>
          </button>
        </div>
      </nav>
      <main className="main">
        <Suspense fallback={<div className="page"><Spinner /></div>}>{page}</Suspense>
      </main>
      <Toasts />
      <CrashDialog instances={instances.data ?? []} />
      {dragging && <div className="drop-overlay">松开以导入模组、资源包、光影包或整合包</div>}
      {dropped && <Suspense fallback={<Spinner />}><DropHandler paths={dropped} onClose={() => setDropped(null)} /></Suspense>}
    </div>
  );
}

function Toasts() {
  const { toasts, dismiss } = useApp(useShallow((s) => ({ toasts: s.toasts, dismiss: s.dismiss })));
  return (
    <div className="toasts" role="status" aria-live="polite">
      {toasts.map((t) => (
        <div key={t.id} className={`toast ${t.kind}`}>
          <div className="grow">
            <div>{t.title}</div>
            {t.detail && <div className="detail">{t.detail}</div>}
            {t.action && (
              <button className="btn btn-sm" style={{ marginTop: 6 }} onClick={t.action.run}>
                {t.action.label}
              </button>
            )}
          </div>
          <button className="btn btn-ghost btn-icon btn-sm" onClick={() => dismiss(t.id)} aria-label="关闭">
            <X size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}

function CrashDialog({ instances }: { instances: Instance[] }) {
  const { lastExit, setLastExit, navigate } = useApp(
    useShallow((s) => ({ lastExit: s.lastExit, setLastExit: s.setLastExit, navigate: s.navigate })),
  )
  if (!lastExit) return null;
  const inst = instances.find((i) => i.id === lastExit.instanceId);
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && setLastExit(null)}
      title={`${inst?.name ?? "游戏"} 异常退出`}
      description={`退出码 ${lastExit.code ?? "未知"}，运行了 ${lastExit.durationSecs} 秒`}
      wide
      footer={
        <>
          <Button onClick={() => setLastExit(null)}>关闭</Button>
          <Button
            variant="primary"
            onClick={() => {
              setLastExit(null);
              navigate({ page: "instance", instanceId: lastExit.instanceId, tab: "logs" });
            }}
          >
            查看日志
          </Button>
        </>
      }
    >
      {lastExit.findings.length === 0 ? (
        <Notice kind="info" title="没有找到可确定的原因">
          日志中没有匹配已知崩溃特征的内容。请在“日志”页查看完整日志和崩溃报告，或导出诊断包寻求帮助。
        </Notice>
      ) : (
        <div className="col" style={{ gap: 12 }}>
          {lastExit.findings.map((f) => (
            <div key={f.id} className="panel panel-pad">
              <div className="row">
                <strong className="grow">{f.title}</strong>
                <span className={`badge ${f.confidence === "high" ? "danger" : "warn"}`}>{f.confidence === "high" ? "依据明确" : "可能原因"}</span>
              </div>
              <p className="small subtle" style={{ marginTop: 4 }}>{f.suggestion}</p>
              <pre className="mono small selectable" style={{ whiteSpace: "pre-wrap", background: "var(--surface-2)", padding: 8, borderRadius: 4, marginTop: 8, maxHeight: 120, overflow: "auto" }}>{f.evidence}</pre>
            </div>
          ))}
          <p className="small muted">以上分析基于日志中的匹配行，仅供排查参考。</p>
        </div>
      )}
      {lastExit.crashReport && <p className="small muted" style={{ marginTop: 8 }}>崩溃报告：{lastExit.crashReport}</p>}
    </Dialog>
  );
}
