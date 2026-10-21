// Dev-only UI driver for the real app window via WebView2's remote debugging port.
// Start the app with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9223
// Usage: node scripts/ui-drive.mjs <step-file.json>
//   steps: [{"eval": "js"}, {"shot": "out.png"}, {"wait": 500}, {"size": [w,h]}, {"dark": true}]
import { readFileSync, writeFileSync } from "node:fs";

const port = process.env.CDP_PORT ?? "9223";
const steps = JSON.parse(readFileSync(process.argv[2], "utf8"));
const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = targets.find((t) => t.type === "page");
if (!page) throw new Error("no page target");
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let id = 0;
const pending = new Map();
ws.addEventListener("message", (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) {
    pending.get(m.id)(m);
    pending.delete(m.id);
  }
});
const send = (method, params = {}) =>
  new Promise((res) => {
    const i = ++id;
    pending.set(i, res);
    ws.send(JSON.stringify({ id: i, method, params }));
  });

for (const s of steps) {
  if (s.eval) {
    const r = await send("Runtime.evaluate", { expression: s.eval, awaitPromise: true, returnByValue: true });
    const v = r.result?.result?.value;
    if (r.result?.exceptionDetails) console.log("EXC", JSON.stringify(r.result.exceptionDetails).slice(0, 400));
    else if (v !== undefined) console.log(typeof v === "string" ? v : JSON.stringify(v));
  } else if (s.shot) {
    const r = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(s.shot, Buffer.from(r.result.data, "base64"));
    console.log("saved", s.shot);
  } else if (s.wait) {
    await new Promise((r) => setTimeout(r, s.wait));
  } else if (s.size) {
    await send("Emulation.setDeviceMetricsOverride", { width: s.size[0], height: s.size[1], deviceScaleFactor: s.scale ?? 1, mobile: false });
  } else if (s.resetSize) {
    await send("Emulation.clearDeviceMetricsOverride");
  } else if (s.dark !== undefined) {
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: s.dark ? "dark" : "light" }] });
  }
}
ws.close();
