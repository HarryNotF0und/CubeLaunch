import { useCallback, useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, type Loader } from "../lib/api";
import { useAction } from "../lib/hooks";
import { useApp } from "../lib/store";
import { loaderName } from "../lib/format";
import { Button, Dialog } from "../components/ui";
import { useVersionList, VersionPicker } from "../components/VersionPicker";
import { LoaderPicker } from "../components/LoaderPicker";

export function CreateInstanceDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const versions = useVersionList();
  const [name, setName] = useState("");
  const [nameTouched, setNameTouched] = useState(false);
  const [mc, setMc] = useState("");
  const [loader, setLoader] = useState<Loader>("vanilla");
  const [lv, setLv] = useState<string | null>(null);
  const [group, setGroup] = useState("");
  const { busy, run } = useAction();
  const navigate = useApp((s) => s.navigate);
  const setTarget = useApp((s) => s.setTargetInstance);
  const qc = useQueryClient();

  useEffect(() => {
    if (open && !mc && versions.data) setMc(versions.data.latestRelease);
  }, [open, mc, versions.data]);
  useEffect(() => {
    if (!nameTouched) setName(mc ? `${mc}${loader !== "vanilla" ? ` ${loaderName[loader]}` : ""}` : "");
  }, [mc, loader, nameTouched]);

  const onLoader = useCallback((l: Loader, v: string | null) => {
    setLoader(l);
    setLv(v);
  }, []);

  const reason = !mc ? "请选择 Minecraft 版本" : !name.trim() ? "请填写实例名称" : loader !== "vanilla" && !lv ? "请选择可用的加载器版本" : null;

  async function create() {
    const inst = await run(() => api.createInstance({ name: name.trim(), mcVersion: mc, loader, loaderVersion: lv, group: group.trim() || null }), {
      success: "实例已创建，正在后台下载游戏文件",
    });
    if (inst) {
      qc.invalidateQueries({ queryKey: ["instances"] });
      setTarget(inst.id);
      onOpenChange(false);
      setNameTouched(false);
      navigate({ page: "instance", instanceId: inst.id });
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      wide
      title="新建实例"
      description="实例拥有独立的模组、配置、存档等文件；游戏本体和依赖库在实例之间共享，只下载一次。"
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant="primary" busy={busy} disabledReason={reason} onClick={create}>
            创建并安装
          </Button>
        </>
      }
    >
      <div className="field">
        <label htmlFor="inst-name">名称</label>
        <input id="inst-name" className="input" value={name} maxLength={64} onChange={(e) => { setName(e.target.value); setNameTouched(true); }} />
      </div>
      <div className="field">
        <label>Minecraft 版本{mc && <span className="muted">：{mc}</span>}</label>
        <VersionPicker value={mc} onChange={setMc} />
      </div>
      <div className="field">
        <label>模组加载器</label>
        <LoaderPicker mc={mc} loader={loader} version={lv} onChange={onLoader} />
      </div>
      <div className="field" style={{ marginBottom: 0 }}>
        <label htmlFor="inst-group">分组（可选）</label>
        <input id="inst-group" className="input" value={group} onChange={(e) => setGroup(e.target.value)} placeholder="例如：生存、整合包" />
      </div>
    </Dialog>
  );
}
