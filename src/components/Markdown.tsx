import { useMemo } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";

/** Minimal, safe Markdown/HTML-to-text renderer for project descriptions.
 *  No raw HTML is injected: the source is escaped first, then a small subset of
 *  Markdown (headings, bold, links, images, lists, code) is converted. */
export function Markdown({ source, format }: { source: string; format: string }) {
  const html = useMemo(() => (format === "html" ? htmlToSafe(source) : mdToSafe(source)), [source, format]);
  return (
    <div
      className="md"
      onClick={(e) => {
        const a = (e.target as HTMLElement).closest("a");
        if (a) {
          e.preventDefault();
          const href = a.getAttribute("href") ?? "";
          if (href.startsWith("https://")) void openUrl(href);
        }
      }}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}

function esc(s: string) {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function safeUrl(u: string) {
  return /^https:\/\/[^\s"'<>]+$/.test(u) ? u : "#";
}

function inline(s: string) {
  return s
    .replace(/!\[([^\]]*)\]\(([^)\s]+)[^)]*\)/g, (_m, alt, u) => `<img alt="${alt}" src="${safeUrl(u.replace(/&amp;/g, "&"))}" loading="lazy">`)
    .replace(/\[([^\]]+)\]\(([^)\s]+)[^)]*\)/g, (_m, t, u) => `<a href="${safeUrl(u.replace(/&amp;/g, "&"))}">${t}</a>`)
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/__([^_]+)__/g, "<strong>$1</strong>")
    .replace(/`([^`]+)`/g, "<code>$1</code>");
}

function mdToSafe(src: string): string {
  const lines = esc(src.slice(0, 60_000)).split(/\r?\n/);
  const out: string[] = [];
  let inList = false;
  let inCode = false;
  for (const raw of lines) {
    const l = raw.trimEnd();
    if (l.startsWith("```")) {
      out.push(inCode ? "</pre>" : "<pre>");
      inCode = !inCode;
      continue;
    }
    if (inCode) {
      out.push(l);
      continue;
    }
    const li = /^\s*[-*+]\s+(.*)/.exec(l);
    if (li) {
      if (!inList) out.push("<ul>");
      inList = true;
      out.push(`<li>${inline(li[1])}</li>`);
      continue;
    }
    if (inList) {
      out.push("</ul>");
      inList = false;
    }
    const h = /^(#{1,6})\s+(.*)/.exec(l);
    if (h) out.push(`<h3>${inline(h[2])}</h3>`);
    else if (l.trim() === "") out.push("");
    else if (/^&lt;[a-z/!]/i.test(l.trim())) continue; // drop embedded HTML tags
    else out.push(`<p>${inline(l)}</p>`);
  }
  if (inList) out.push("</ul>");
  if (inCode) out.push("</pre>");
  return out.join("\n");
}

function htmlToSafe(src: string): string {
  // Convert HTML to plain paragraphs + images/links, discarding everything else.
  const doc = new DOMParser().parseFromString(src.slice(0, 100_000), "text/html");
  const out: string[] = [];
  const walk = (n: Node) => {
    if (n.nodeType === Node.TEXT_NODE) {
      const t = n.textContent?.trim();
      if (t) out.push(esc(t) + " ");
      return;
    }
    if (!(n instanceof HTMLElement)) return;
    const tag = n.tagName.toLowerCase();
    if (tag === "script" || tag === "style" || tag === "iframe") return;
    if (tag === "img") {
      out.push(`<img src="${safeUrl(n.getAttribute("src") ?? "")}" alt="" loading="lazy">`);
      return;
    }
    if (tag === "a") {
      out.push(`<a href="${safeUrl(n.getAttribute("href") ?? "")}">${esc(n.textContent ?? "")}</a> `);
      return;
    }
    const block = ["p", "div", "br", "li", "h1", "h2", "h3", "h4", "tr"].includes(tag);
    n.childNodes.forEach(walk);
    if (block) out.push("<br>");
  };
  doc.body.childNodes.forEach(walk);
  return out.join("").replace(/(<br>\s*){3,}/g, "<br><br>");
}
export const mdToSafeForTest = mdToSafe;
