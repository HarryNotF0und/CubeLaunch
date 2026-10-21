import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage, type ExitInfo, type Job, type RunningGame } from "./api";
import { useApp } from "./store";

/** Subscribe to backend events once at the app root. */
export function useBackendEvents() {
  const qc = useQueryClient();
  const { setJobs, setRunning, setLastExit, toast } = useApp.getState();
  useEffect(() => {
    let prev = new Map<string, string>();
    const unsubs: Promise<() => void>[] = [];
    api.listJobs().then(setJobs).catch(() => {});
    api.runningGames().then(setRunning).catch(() => {});
    unsubs.push(
      listen<Job[]>("jobs://update", (e) => {
        setJobs(e.payload);
        const next = new Map(e.payload.map((j) => [j.id, j.state]));
        for (const j of e.payload) {
          const before = prev.get(j.id);
          if (before && before !== j.state) {
            if (j.state === "done") {
              toast({ kind: "success", title: `${j.title} 已完成` });
              qc.invalidateQueries({ queryKey: ["instances"] });
              qc.invalidateQueries({ queryKey: ["content"] });
              qc.invalidateQueries({ queryKey: ["java"] });
            } else if (j.state === "failed") {
              toast({ kind: "error", title: `${j.title} 失败`, detail: j.error?.message });
              qc.invalidateQueries({ queryKey: ["instances"] });
            }
          }
        }
        prev = next;
      }),
    );
    unsubs.push(listen("instances://changed", () => qc.invalidateQueries({ queryKey: ["instances"] })));
    unsubs.push(listen("content://changed", () => qc.invalidateQueries({ queryKey: ["content"] })));
    unsubs.push(
      listen<RunningGame>("game://started", () => {
        api.runningGames().then(setRunning).catch(() => {});
      }),
    );
    unsubs.push(
      listen<ExitInfo>("game://exited", (e) => {
        api.runningGames().then(setRunning).catch(() => {});
        qc.invalidateQueries({ queryKey: ["instances"] });
        if (e.payload.crashed) setLastExit(e.payload);
      }),
    );
    return () => {
      unsubs.forEach((p) => p.then((f) => f()));
    };
  }, [qc, setJobs, setRunning, setLastExit, toast]);
}

export function useInstances() {
  return useQuery({ queryKey: ["instances"], queryFn: api.listInstances, staleTime: 10_000 });
}

export function useAccounts() {
  return useQuery({ queryKey: ["accounts"], queryFn: api.listAccounts });
}

export function useSystemInfo() {
  return useQuery({ queryKey: ["system"], queryFn: api.systemInfo, staleTime: 60_000 });
}

export function useDebounced<T>(value: T, ms = 300): T {
  const [v, setV] = useState(value);
  useEffect(() => {
    const h = setTimeout(() => setV(value), ms);
    return () => clearTimeout(h);
  }, [value, ms]);
  return v;
}

/** Run an async action with busy state and error toast; prevents double submit. */
export function useAction() {
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const toast = useApp((s) => s.toast);
  async function run<T>(fn: () => Promise<T>, opts?: { success?: string; error?: string }): Promise<T | undefined> {
    if (busyRef.current) return undefined;
    busyRef.current = true;
    setBusy(true);
    try {
      const r = await fn();
      if (opts?.success) toast({ kind: "success", title: opts.success });
      return r;
    } catch (e) {
      const detail = typeof e === "object" && e && "detail" in e ? String((e as { detail?: string }).detail ?? "") : undefined;
      toast({ kind: "error", title: opts?.error ? `${opts.error}：${errorMessage(e)}` : errorMessage(e), detail: detail || undefined });
      return undefined;
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }
  return { busy, run };
}

export function useTheme(theme: string | undefined) {
  useEffect(() => {
    const root = document.documentElement;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme !== "light" && mq.matches);
      root.dataset.theme = dark ? "dark" : "light";
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [theme]);
}
