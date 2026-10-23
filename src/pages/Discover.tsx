import { useEffect, useMemo, useRef, useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, Download, ExternalLink, Heart, Package } from "lucide-react";
import { api, type ContentKind, type SearchHit } from "../lib/api";
import { useAction, useDebounced, useInstances } from "../lib/hooks";
import { useApp } from "../lib/store";
import { useShallow } from "zustand/react/shallow";
import { formatBytes, formatCount, isoDate, kindName, loaderName } from "../lib/format";
import { Button, Empty, ErrorState, ExtLink, Notice, SearchInput, Spinner, Switch } from "../components/ui";
import { InstallPlanDialog } from "../dialogs/InstallPlan";
import { Markdown } from "../components/Markdown";

const PAGE = 20;
const sorts = [
  { id: "relevance", label: "相关度" },
  { id: "downloads", label: "下载量" },
  { id: "follows", label: "关注数" },
  { id: "updated", label: "最近更新" },
  { id: "newest", label: "最新发布" },
];

export function DiscoverPage() {
  const instances = useInstances();
  const { targetInstance, setTargetInstance } = useApp(useShallow((s) => ({ targetInstance: s.targetInstance, setTargetInstance: s.setTargetInstance })));
  const [source, setSource] = useState<"modrinth" | "curseforge">("modrinth");
  const [kind, setKind] = useState<ContentKind>("mod");
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState("relevance");
  const [category, setCategory] = useState("");
  const [pagination, setPagination] = useState({ key: "", page: 0 });
  const resultsRef = useRef<HTMLDivElement>(null);
  const [matchInstance, setMatchInstance] = useState(true);
  const [selected, setSelected] = useState<SearchHit | null>(null);
  const dq = useDebounced(query, 350);
  const inst = instances.data?.find((i) => i.id === targetInstance) ?? null;
  const sources = useQuery({ queryKey: ["sources"], queryFn: api.contentSources });
  const categories = useQuery({ queryKey: ["categories"], queryFn: api.contentCategories, staleTime: 3600_000, enabled: source === "modrinth" });

  const filterByInstance = matchInstance && inst && kind !== "modpack";
  const loaderFacet = filterByInstance && kind === "mod" && inst.loader !== "vanilla" ? (inst.loader === "neoforge" && inst.mcVersion === "1.20.1" ? "neoforge,forge" : inst.loader) : null;
  // Derive the page before querying: an effect would issue a request for the old page first.
  const searchKey = JSON.stringify([source, kind, dq, sort, category, filterByInstance ? inst!.mcVersion : "", loaderFacet]);
  const page = pagination.key === searchKey ? pagination.page : 0;
  if (pagination.key !== searchKey) setPagination({ key: searchKey, page: 0 });
  const setPage = (next: number) => setPagination({ key: searchKey, page: next });
  useEffect(() => { resultsRef.current?.scrollTo({ top: 0 }); }, [searchKey, page]);
  const search = useQuery({
    queryKey: ["search", source, kind, dq, sort, category, page, filterByInstance ? inst!.mcVersion : "", loaderFacet],
    queryFn: () => {
      return api.contentSearch(source, {
        query: dq,
        kind,
        gameVersion: filterByInstance ? inst!.mcVersion : null,
        loader: loaderFacet,
        categories: category ? [category] : [],
        sort,
        offset: page * PAGE,
        limit: PAGE,
      });
    },
    placeholderData: keepPreviousData,
    staleTime: 30_000,
    enabled: source === "modrinth" || !!sources.data?.curseforge,
    retry: false,
  });
  const cats = useMemo(() => (categories.data ?? []).filter(([, t]) => t === kind).map(([n]) => n).sort(), [categories.data, kind]);
  const total = search.data?.total ?? 0;
  const pages = Math.max(1, Math.ceil(total / PAGE));

  return (
    <div className="page" style={{ display: "flex", flexDirection: "column", overflow: "hidden" }}>
      <div className="page-header">
        <h1>发现内容</h1>
        <div className="spacer" />
        <span className="small subtle">安装到</span>
        <select className="select" value={targetInstance ?? ""} onChange={(e) => setTargetInstance(e.target.value || null)} aria-label="安装目标实例" style={{ maxWidth: 260 }}>
          <option value="">未选择实例</option>
          {(instances.data ?? []).map((i) => <option key={i.id} value={i.id}>{i.name}（{i.mcVersion} · {loaderName[i.loader]}）</option>)}
        </select>
      </div>
      <div className="row row-wrap" style={{ marginBottom: 12 }}>
        <div className="btn-group" role="tablist" aria-label="内容类型">
          {(["mod", "shader", "resourcepack", "modpack"] as ContentKind[]).map((k) => (
            <button key={k} role="tab" aria-selected={kind === k} className={`btn ${kind === k ? "active" : ""}`} onClick={() => { setKind(k); setCategory(""); setSelected(null); }}>{kindName[k]}</button>
          ))}
        </div>
        <SearchInput value={query} onChange={setQuery} placeholder={`搜索${kindName[kind]}`} />
        <select className="select" value={source} onChange={(e) => { setSource(e.target.value as "modrinth" | "curseforge"); setCategory(""); setSelected(null); }} aria-label="来源">
          <option value="modrinth">Modrinth</option>
          <option value="curseforge">CurseForge{sources.data && !sources.data.curseforge ? "（未配置）" : ""}</option>
        </select>
        <select className="select" value={sort} onChange={(e) => setSort(e.target.value)} aria-label="排序">
          {sorts.map((s) => <option key={s.id} value={s.id}>{s.label}</option>)}
        </select>
        {source === "modrinth" && cats.length > 0 && (
          <select className="select" value={category} onChange={(e) => setCategory(e.target.value)} aria-label="分类">
            <option value="">全部分类</option>
            {cats.map((c) => <option key={c} value={c}>{c}</option>)}
          </select>
        )}
        {inst && kind !== "modpack" && (
          <label className="check small"><Switch checked={matchInstance} onChange={setMatchInstance} label="只显示兼容当前实例的内容" /> 匹配 {inst.mcVersion}{kind === "mod" ? ` / ${loaderName[inst.loader]}` : ""}</label>
        )}
      </div>
      {source === "curseforge" && sources.data && !sources.data.curseforge ? (
        <Notice kind="warn" title="CurseForge 未配置">{sources.data.curseforgeMessage}</Notice>
      ) : (
        <div className={`discover grow ${selected ? "has-detail" : ""}`} style={{ minHeight: 0 }}>
          <div className="discover-results panel" style={{ overflow: "hidden" }}>
            <div ref={resultsRef} aria-busy={search.isFetching} style={{ flex: 1, overflow: "auto", opacity: search.isPlaceholderData ? 0.55 : 1 }}>
              {search.isLoading ? <Spinner label="正在搜索" /> : search.error ? <ErrorState error={search.error} onRetry={() => search.refetch()} /> : search.data && search.data.hits.length === 0 ? (
                <Empty title="没有找到结果">{filterByInstance ? "可以关闭“匹配实例”或换个关键词试试。" : "换个关键词试试。"}</Empty>
              ) : (
                search.data?.hits.map((h) => (
                  <div key={h.id} className={`result ${selected?.id === h.id ? "selected" : ""}`} onClick={() => setSelected(h)} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSelected(h); } }} tabIndex={0} role="button">
                    {h.iconUrl ? <img src={h.iconUrl} alt="" loading="lazy" /> : <div className="proj-icon" />}
                    <div className="grow" style={{ minWidth: 0 }}>
                      <div className="row"><strong className="ellipsis">{h.title}</strong><span className="small muted ellipsis">{h.author}</span></div>
                      <div className="small subtle ellipsis">{h.description}</div>
                      <div className="row small muted" style={{ marginTop: 2 }}>
                        <span className="row" style={{ gap: 3 }}><Download size={12} />{formatCount(h.downloads)}</span>
                        <span className="row" style={{ gap: 3 }}><Heart size={12} />{formatCount(h.follows)}</span>
                        {h.clientSide === "unsupported" && <span className="badge warn">仅服务端</span>}
                        <span className="ellipsis">{h.categories.slice(0, 4).join(" · ")}</span>
                      </div>
                    </div>
                  </div>
                ))
              )}
            </div>
            {total > 0 && (
              <div className="row" style={{ padding: 8, borderTop: "1px solid var(--border)" }}>
                <span className="small muted grow" role="status">{search.isFetching ? "加载中…" : `共 ${formatCount(total)} 个结果`}</span>
                <Button size="sm" icon disabled={page === 0 || search.isFetching} onClick={() => setPage(page - 1)} aria-label="上一页"><ChevronLeft size={14} /></Button>
                <span className="small">{page + 1} / {pages}</span>
                <Button size="sm" icon disabled={page + 1 >= pages || search.isFetching} onClick={() => setPage(page + 1)} aria-label="下一页"><ChevronRight size={14} /></Button>
              </div>
            )}
          </div>
          <div className="detail-pane-wrap panel">
            {selected ? <ProjectDetail key={selected.source + selected.id} hit={selected} onBack={() => setSelected(null)} /> : <Empty icon={<Package size={36} />} title="选择一个项目查看详情">{inst ? `安装目标：${inst.name}` : "先在右上角选择安装目标实例"}</Empty>}
          </div>
        </div>
      )}
    </div>
  );
}

function ProjectDetail({ hit, onBack }: { hit: SearchHit; onBack: () => void }) {
  const instances = useInstances();
  const target = useApp((s) => s.targetInstance);
  const inst = instances.data?.find((i) => i.id === target) ?? null;
  const [showAll, setShowAll] = useState(false);
  const [plan, setPlan] = useState<{ versionId: string | null } | null>(null);
  const [tab, setTab] = useState<"about" | "versions">("about");
  const project = useQuery({ queryKey: ["project", hit.source, hit.id], queryFn: () => api.contentProject(hit.source, hit.id) });
  const isPack = hit.kind === "modpack";
  // Mods need a loader: for a vanilla target show all versions plus a notice
  // instead of requesting an instance-filtered list that can only fail.
  const noLoader = !!inst && hit.kind === "mod" && inst.loader === "vanilla";
  const unfiltered = showAll || isPack || !inst || noLoader;
  const versions = useQuery({
    queryKey: ["versions", hit.source, hit.id, isPack ? null : inst?.id, unfiltered],
    queryFn: () => api.contentVersions(hit.source, hit.id, hit.kind, isPack ? null : inst?.id ?? null, unfiltered),
    retry: false,
  });
  const { run, busy } = useAction();
  const navigate = useApp((s) => s.navigate);
  const p = project.data;
  const compatible = !!inst && !showAll && !isPack && !noLoader;
  const noCompatible = compatible && versions.data && versions.data.length === 0;

  async function installPack(versionId: string) {
    const i = await run(() => api.installModrinthModpack(versionId, null), { success: "已开始安装整合包" });
    if (i) navigate({ page: "instance", instanceId: i.id });
  }

  return (
    <>
      <div style={{ padding: 16, borderBottom: "1px solid var(--border)" }}>
        <div className="row">
          <button className="btn btn-ghost btn-sm" onClick={onBack} aria-label="返回结果">←</button>
          {hit.iconUrl ? <img className="proj-icon" src={hit.iconUrl} alt="" /> : <div className="proj-icon" />}
          <div className="grow" style={{ minWidth: 0 }}>
            <h2 className="ellipsis">{hit.title}</h2>
            <div className="small muted ellipsis">{p?.author || hit.author} · {hit.source === "modrinth" ? "Modrinth" : "CurseForge"}{p?.license ? ` · ${p.license}` : ""}</div>
          </div>
        </div>
        <div className="row" style={{ marginTop: 12 }}>
          {isPack ? (
            <Button variant="primary" busy={busy} disabledReason={hit.source !== "modrinth" ? "CurseForge 整合包请下载后通过“导入”安装" : !versions.data?.length ? "没有可用版本" : null}
              onClick={() => installPack(versions.data![0].id)}>安装为新实例</Button>
          ) : (
            <Button variant="primary" disabledReason={!inst ? "请先选择安装目标实例" : noLoader ? "原版实例无法安装模组" : noCompatible ? "没有与该实例兼容的版本" : hit.clientSide === "unsupported" ? "仅服务端内容，不适用于客户端" : null} onClick={() => setPlan({ versionId: null })}>
              安装最新兼容版本
            </Button>
          )}
          {p?.pageUrl && <ExtLink href={p.pageUrl} className="btn btn-ghost"><ExternalLink size={14} /> 官网页面</ExtLink>}
        </div>
        {inst && !isPack && <p className="hint" style={{ marginTop: 8 }}>目标：{inst.name}（{inst.mcVersion} · {loaderName[inst.loader]}）</p>}
        {noLoader && (
          <div style={{ marginTop: 8 }}>
            <Notice kind="info" title="原版实例无法加载模组">
              请在右上角选择一个 Fabric / Forge / NeoForge 实例，或在该实例的“概览”中更换加载器后再安装。
            </Notice>
          </div>
        )}
        {noCompatible && <div style={{ marginTop: 8 }}><Notice kind="warn" title="没有兼容版本">该项目没有声明支持 {inst!.mcVersion}{hit.kind === "mod" ? ` / ${loaderName[inst!.loader]}` : ""} 的版本，不会自动安装其他版本。</Notice></div>}
      </div>
      <div className="tabs-list" style={{ padding: "0 16px", marginBottom: 0 }}>
        <button className="tab" data-state={tab === "about" ? "active" : ""} onClick={() => setTab("about")}>简介</button>
        <button className="tab" data-state={tab === "versions" ? "active" : ""} onClick={() => setTab("versions")}>版本</button>
      </div>
      <div className="detail-pane" style={{ flex: 1 }}>
        {tab === "about" ? (
          project.isLoading ? <Spinner /> : project.error ? <ErrorState error={project.error} onRetry={() => project.refetch()} /> : p && (
            <div className="col" style={{ gap: 12 }}>
              <p>{p.description}</p>
              <div className="row row-wrap small">
                <span className="badge">下载 {formatCount(p.downloads)}</span>
                {p.updated && <span className="badge">更新于 {isoDate(p.updated)}</span>}
                {p.clientSide && p.clientSide !== "unknown" && <span className="badge">客户端：{sideName(p.clientSide)}</span>}
                {p.serverSide && p.serverSide !== "unknown" && <span className="badge">服务端：{sideName(p.serverSide)}</span>}
                {p.loaders.slice(0, 6).map((l) => <span key={l} className="badge info">{l}</span>)}
              </div>
              {p.gameVersions.length > 0 && <p className="small muted">支持版本：{summarizeVersions(p.gameVersions)}</p>}
              {p.links.length > 0 && <div className="row row-wrap">{p.links.map((l) => <ExtLink key={l.url} href={l.url} className="btn btn-sm btn-ghost">{l.label}</ExtLink>)}</div>}
              <Markdown source={p.body} format={p.bodyFormat} />
            </div>
          )
        ) : (
          <div className="col" style={{ gap: 8 }}>
            {inst && !isPack && !noLoader && <label className="check small"><Switch checked={showAll} onChange={setShowAll} label="显示所有版本" /> 显示不兼容的版本（不推荐）</label>}
            {versions.isLoading ? <Spinner /> : versions.error ? <ErrorState error={versions.error} onRetry={() => versions.refetch()} /> : (versions.data ?? []).length === 0 ? <Empty title="没有可用版本" /> : (
              <div className="list">
                {versions.data!.slice(0, 60).map((v) => {
                  const f = v.files.find((x) => x.primary) ?? v.files[0];
                  return (
                    <div key={v.id} className="list-row">
                      <div className="grow" style={{ minWidth: 0 }}>
                        <div className="row"><span className="ellipsis">{v.versionNumber}</span>{v.versionType !== "release" && <span className="badge warn">{v.versionType === "beta" ? "测试版" : "早期版"}</span>}</div>
                        <div className="small muted ellipsis">{v.loaders.join(", ")} · {summarizeVersions(v.gameVersions)} · {isoDate(v.datePublished)}{f ? ` · ${formatBytes(f.size)}` : ""}</div>
                      </div>
                      {isPack ? (
                        <Button size="sm" busy={busy} disabledReason={hit.source !== "modrinth" ? "请下载后导入" : null} onClick={() => installPack(v.id)}>安装</Button>
                      ) : (
                        <Button size="sm" disabledReason={!inst ? "请先选择实例" : noLoader ? "原版实例无法安装模组" : f && !f.url ? "作者禁止第三方下载" : null} onClick={() => setPlan({ versionId: v.id })}>安装</Button>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
      {plan && inst && <InstallPlanDialog source={hit.source} inst={inst} projectId={hit.id} versionId={plan.versionId} kind={hit.kind} title={hit.title} onClose={() => setPlan(null)} />}
    </>
  );
}

function sideName(s: string) {
  return ({ required: "必需", optional: "可选", unsupported: "不支持" } as Record<string, string>)[s] ?? s;
}

function summarizeVersions(v: string[]): string {
  const rel = v.filter((x) => /^\d+\.\d+(\.\d+)?$/.test(x));
  if (rel.length === 0) return v.slice(0, 3).join(", ");
  if (rel.length <= 4) return rel.join(", ");
  return `${rel[0]} – ${rel[rel.length - 1]}（${rel.length} 个版本）`;
}
