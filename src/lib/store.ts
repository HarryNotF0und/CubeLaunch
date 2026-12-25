import { create } from "zustand";
import type { ExitInfo, GlobalSettings, Job, JobState, RunningGame } from "./api";

export type Page = "home" | "instances" | "instance" | "discover" | "downloads" | "accounts" | "settings";

export interface Route {
  page: Page;
  instanceId?: string;
  tab?: string;
}

export interface Toast {
  id: number;
  kind: "info" | "success" | "error" | "warning";
  title: string;
  detail?: string | null;
  action?: { label: string; run: () => void };
}

interface AppStore {
  route: Route;
  navigate: (r: Route) => void;
  toasts: Toast[];
  toast: (t: Omit<Toast, "id">) => void;
  dismiss: (id: number) => void;
  jobs: Job[];
  activeJobs: Job[];
  activeByInstance: ReadonlyMap<string, Job>;
  setJobs: (j: Job[]) => void;
  running: Record<string, RunningGame>;
  setRunning: (r: RunningGame[]) => void;
  lastExit: ExitInfo | null;
  setLastExit: (e: ExitInfo | null) => void;
  settings: GlobalSettings | null;
  setSettings: (s: GlobalSettings) => void;
  /** Instance that Discover installs into. */
  targetInstance: string | null;
  setTargetInstance: (id: string | null) => void;
}

let toastSeq = 1;

export const useApp = create<AppStore>((set) => ({
  route: { page: "home" },
  navigate: (route) => set({ route }),
  toasts: [],
  toast: (t) => {
    const id = toastSeq++;
    set((s) => ({ toasts: [...s.toasts.slice(-3), { ...t, id }] }));
    const ttl = t.kind === "error" ? 9000 : 4500;
    setTimeout(() => set((s) => ({ toasts: s.toasts.filter((x) => x.id !== id) })), ttl);
  },
  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((x) => x.id !== id) })),
  jobs: [],
  activeJobs: [],
  activeByInstance: new Map(),
  setJobs: (jobs) => {
    const activeJobs = jobs.filter((job) => isActiveJob(job.state));
    // Preserve queue order when multiple jobs target the same instance.
    const activeByInstance = new Map<string, Job>();
    for (const job of activeJobs) {
      if (job.instanceId && !activeByInstance.has(job.instanceId)) activeByInstance.set(job.instanceId, job);
    }
    set({ jobs, activeJobs, activeByInstance });
  },
  running: {},
  setRunning: (r) => set({ running: Object.fromEntries(r.map((g) => [g.instanceId, g])) }),
  lastExit: null,
  setLastExit: (lastExit) => set({ lastExit }),
  settings: null,
  setSettings: (settings) => set({ settings }),
  targetInstance: null,
  setTargetInstance: (targetInstance) => set({ targetInstance }),
}));

export const isActiveJob = (s: JobState) => s === "queued" || s === "downloading" || s === "installing" || s === "paused";
