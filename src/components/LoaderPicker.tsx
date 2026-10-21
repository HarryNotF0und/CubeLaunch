import { useEffect } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type Loader } from "../lib/api";
import { loaderName } from "../lib/format";
import { ErrorState, ExtLink, Notice, Spinner } from "./ui";

const loaders: Loader[] = ["vanilla", "fabric", "forge", "neoforge"];

/** Main loader choice (mutually exclusive) + version list from the loader's official metadata. */
export function LoaderPicker({
  mc,
  loader,
  version,
  onChange,
}: {
  mc: string;
  loader: Loader;
  version: string | null;
  onChange: (loader: Loader, version: string | null) => void;
}) {
  const q = useQuery({
    queryKey: ["loader-versions", loader, mc],
    queryFn: () => api.loaderVersions(loader, mc),
    enabled: !!mc && loader !== "vanilla",
    staleTime: 10 * 60_000,
  });

  // pick the recommended (or first stable) version by default
  useEffect(() => {
    if (loader === "vanilla" || !q.data) return;
    if (version && q.data.some((v) => v.version === version)) return;
    const pick = q.data.find((v) => v.recommended) ?? q.data.find((v) => v.stable) ?? null;
    onChange(loader, pick?.version ?? null);
  }, [q.data, loader, version, onChange]);

  const selected = q.data?.find((v) => v.version === version);

  return (
    <div className="col" style={{ gap: 10 }}>
      <div className="btn-group" role="radiogroup" aria-label="加载器">
        {loaders.map((l) => (
          <button key={l} role="radio" aria-checked={loader === l} className={`btn ${loader === l ? "active" : ""}`} onClick={() => onChange(l, null)}>
            {loaderName[l]}
          </button>
        ))}
      </div>
      {loader === "vanilla" ? (
        <p className="hint">不安装模组加载器。之后可在实例设置中更换。</p>
      ) : !mc ? (
        <p className="hint">请先选择 Minecraft 版本。</p>
      ) : q.isLoading ? (
        <Spinner label={`正在查询 ${loaderName[loader]} 版本`} />
      ) : q.error ? (
        <ErrorState error={q.error} onRetry={() => q.refetch()} title="无法获取加载器版本" />
      ) : q.data && q.data.length === 0 ? (
        <Notice kind="warn" title={`${loaderName[loader]} 不支持 Minecraft ${mc}`}>
          官方元数据中没有适用于该版本的 {loaderName[loader]}。请换一个 Minecraft 版本或加载器。
        </Notice>
      ) : (
        <>
          <select className="select" value={version ?? ""} onChange={(e) => onChange(loader, e.target.value || null)} aria-label="加载器版本">
            {q.data!.map((v) => (
              <option key={v.version} value={v.version}>
                {v.version}
                {v.recommended ? "（推荐）" : ""}
                {v.experimental ? "（测试版）" : ""}
              </option>
            ))}
          </select>
          {selected?.experimental && (
            <Notice kind="warn" title="这是测试版本">该版本被标记为 beta / 不稳定，可能存在问题，建议选择推荐版本。</Notice>
          )}
          {loader === "forge" && (
            <p className="hint">
              Forge 的开发依赖其下载页广告收入。如果你常用 Forge，可以在 <ExtLink href="https://files.minecraftforge.net">files.minecraftforge.net</ExtLink> 支持开发者。
            </p>
          )}
        </>
      )}
    </div>
  );
}
