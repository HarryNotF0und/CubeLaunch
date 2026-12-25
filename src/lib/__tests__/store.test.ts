import { expect, it } from "vitest";
import type { Job } from "../api";
import { useApp } from "../store";

it("indexes the first active job per instance and removes stale entries", () => {
  const { setJobs } = useApp.getState();
  const first: Job = {
    id: "1", instanceId: "a", kind: "install", title: "Install", state: "paused", phase: "",
    totalBytes: 0, doneBytes: 0, totalFiles: 0, doneFiles: 0, speed: 0, createdAt: 0, updatedAt: 0,
  };
  const second: Job = { ...first, id: "2", state: "queued" };
  const global = { ...first, id: "3", instanceId: null };
  setJobs([first, second, global]);
  expect(useApp.getState().activeJobs).toEqual([first, second, global]);
  expect(useApp.getState().activeByInstance.size).toBe(1);
  expect(useApp.getState().activeByInstance.get("a")).toBe(first);
  setJobs([{ ...first, state: "done" }, second]);
  expect(useApp.getState().activeByInstance.get("a")).toBe(second);
  setJobs([]);
  expect(useApp.getState().activeByInstance.size).toBe(0);
});
