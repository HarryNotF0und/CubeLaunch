import { Play, Square, Wrench } from "lucide-react";
import { api, isAppError, type Instance } from "../lib/api";
import { useAccounts, useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { Button } from "./ui";

/** Primary action for an instance: play / stop / install / repair, with the reason
 *  shown whenever the action is unavailable. */
export function LaunchButton({ inst, size = "md" }: { inst: Instance; size?: "sm" | "md" | "lg" }) {
  const running = useApp((s) => s.running[inst.id]);
  const jobs = useApp((s) => s.jobs);
  const toast = useApp((s) => s.toast);
  const navigate = useApp((s) => s.navigate);
  const accounts = useAccounts();
  const { busy, run } = useAction();
  const job = jobs.find((j) => j.instanceId === inst.id && ["queued", "downloading", "installing", "paused"].includes(j.state));

  if (running) {
    return (
      <Button size={size} variant="danger" busy={busy} onClick={() => run(() => api.killGame(inst.id))}>
        <Square size={14} /> 停止
      </Button>
    );
  }
  if (job) {
    return (
      <Button size={size} variant="primary" disabledReason={`${job.title}进行中`}>
        <Play size={14} /> 启动
      </Button>
    );
  }
  if (inst.installState === "broken" || inst.installState === "pending") {
    return (
      <Button size={size} variant="primary" busy={busy} onClick={() => run(() => api.repairInstance(inst.id), { success: "已开始补全游戏文件" })}>
        <Wrench size={14} /> {inst.installState === "broken" ? "修复" : "安装"}
      </Button>
    );
  }
  const noAccount = accounts.data && !accounts.data.some((a) => a.active);
  return (
    <Button
      size={size}
      variant="primary"
      busy={busy}
      disabledReason={noAccount ? "请先在“账户”页添加账户" : null}
      onClick={() =>
        run(async () => {
          try {
            await api.launch(inst.id);
            toast({ kind: "info", title: `正在启动 ${inst.name}` });
          } catch (e) {
            if (isAppError(e) && e.code === "incomplete") {
              toast({ kind: "warning", title: e.message, action: { label: "修复文件", run: () => api.repairInstance(inst.id) } });
              return;
            }
            if (isAppError(e) && e.code === "java_missing") {
              toast({ kind: "warning", title: e.message, action: { label: "自动下载合适的 Java", run: () => api.repairInstance(inst.id) } });
              return;
            }
            if (isAppError(e) && (e.code === "msa_relogin" || e.code === "no_account")) {
              toast({ kind: "warning", title: e.message, action: { label: "前往账户", run: () => navigate({ page: "accounts" }) } });
              return;
            }
            throw e;
          }
        })
      }
    >
      <Play size={14} /> 启动
    </Button>
  );
}
