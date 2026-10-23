import * as RDialog from "@radix-ui/react-dialog";
import * as RSwitch from "@radix-ui/react-switch";
import * as RSlider from "@radix-ui/react-slider";
import * as RTooltip from "@radix-ui/react-tooltip";
import * as RMenu from "@radix-ui/react-dropdown-menu";
import { AlertTriangle, Info, RefreshCw, XCircle, CheckCircle2, X, Search as SearchIcon } from "lucide-react";
import { forwardRef, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { errorMessage, isAppError, type Instance } from "../lib/api";

type BtnProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "secondary" | "ghost" | "danger" | "danger-solid";
  size?: "sm" | "md" | "lg";
  icon?: boolean;
  busy?: boolean;
  /** Shown as tooltip when disabled, so users know why. */
  disabledReason?: string | null;
};

export const Button = forwardRef<HTMLButtonElement, BtnProps>(function Button(
  { variant = "secondary", size = "md", icon, busy, disabledReason, className = "", children, disabled, ...rest },
  ref,
) {
  const cls = [
    "btn",
    variant === "primary" && "btn-primary",
    variant === "ghost" && "btn-ghost",
    variant === "danger" && "btn-danger",
    variant === "danger-solid" && "btn-danger solid",
    size === "sm" && "btn-sm",
    size === "lg" && "btn-lg",
    icon && "btn-icon",
    className,
  ]
    .filter(Boolean)
    .join(" ");
  const isDisabled = disabled || busy || !!disabledReason;
  const btn = (
    <button ref={ref} className={cls} disabled={isDisabled} aria-busy={busy || undefined} {...rest}>
      {busy && <span className="spinner" style={{ width: 13, height: 13 }} />}
      {children}
    </button>
  );
  if (disabledReason) {
    return (
      <Tip content={disabledReason}>
        <span style={{ display: "inline-flex" }} tabIndex={0}>
          {btn}
        </span>
      </Tip>
    );
  }
  return btn;
});

export function Tip({ content, children, side = "top" }: { content: ReactNode; children: ReactNode; side?: "top" | "bottom" | "left" | "right" }) {
  if (!content) return <>{children}</>;
  return (
    <RTooltip.Root delayDuration={350}>
      <RTooltip.Trigger asChild>{children}</RTooltip.Trigger>
      <RTooltip.Portal>
        <RTooltip.Content className="tooltip" side={side} sideOffset={6}>
          {content}
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
}

export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  wide,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
}) {
  return (
    <RDialog.Root open={open} onOpenChange={onOpenChange}>
      <RDialog.Portal>
        <RDialog.Overlay className="overlay" />
        <RDialog.Content className={`dialog ${wide ? "wide" : ""}`} aria-describedby={undefined}>
          <div className="dialog-head row" style={{ alignItems: "flex-start" }}>
            <div className="grow">
              <RDialog.Title asChild>
                <h2>{title}</h2>
              </RDialog.Title>
              {description && <p>{description}</p>}
            </div>
            <RDialog.Close asChild>
              <button className="btn btn-ghost btn-icon btn-sm" aria-label="关闭">
                <X size={16} />
              </button>
            </RDialog.Close>
          </div>
          {children && <div className="dialog-body">{children}</div>}
          {footer && <div className="dialog-foot">{footer}</div>}
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}

export function Confirm({
  open,
  onOpenChange,
  title,
  children,
  confirmLabel = "确定",
  danger,
  onConfirm,
  busy,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  title: string;
  children?: ReactNode;
  confirmLabel?: string;
  danger?: boolean;
  onConfirm: () => void | Promise<void>;
  busy?: boolean;
}) {
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={title}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant={danger ? "danger-solid" : "primary"} busy={busy} onClick={() => onConfirm()}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      {children}
    </Dialog>
  );
}

export function Switch({ checked, onChange, disabled, label }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; label?: string }) {
  return (
    <RSwitch.Root className="switch" checked={checked} onCheckedChange={onChange} disabled={disabled} aria-label={label}>
      <RSwitch.Thumb className="switch-thumb" />
    </RSwitch.Root>
  );
}

export function Slider({ value, min, max, step, onChange, label }: { value: number; min: number; max: number; step: number; onChange: (v: number) => void; label?: string }) {
  return (
    <RSlider.Root className="slider-root" value={[value]} min={min} max={max} step={step} onValueChange={(v) => onChange(v[0])} aria-label={label}>
      <RSlider.Track className="slider-track">
        <RSlider.Range className="slider-range" />
      </RSlider.Track>
      <RSlider.Thumb className="slider-thumb" aria-label={label} />
    </RSlider.Root>
  );
}

export function Menu({ trigger, children }: { trigger: ReactNode; children: ReactNode }) {
  return (
    <RMenu.Root>
      <RMenu.Trigger asChild>{trigger}</RMenu.Trigger>
      <RMenu.Portal>
        <RMenu.Content className="menu" align="end" sideOffset={4}>
          {children}
        </RMenu.Content>
      </RMenu.Portal>
    </RMenu.Root>
  );
}

export function MenuItem({ children, onSelect, danger, disabled }: { children: ReactNode; onSelect: () => void; danger?: boolean; disabled?: boolean }) {
  return (
    <RMenu.Item className={`menu-item ${danger ? "danger" : ""}`} onSelect={onSelect} disabled={disabled}>
      {children}
    </RMenu.Item>
  );
}

export function MenuSep() {
  return <RMenu.Separator className="menu-sep" />;
}

export function Empty({ icon, title, children, action }: { icon?: ReactNode; title: string; children?: ReactNode; action?: ReactNode }) {
  return (
    <div className="empty">
      {icon}
      <h3>{title}</h3>
      {children && <div className="small">{children}</div>}
      {action && <div style={{ marginTop: 8 }}>{action}</div>}
    </div>
  );
}

export function ErrorState({ error, onRetry, title = "加载失败" }: { error: unknown; onRetry?: () => void; title?: string }) {
  const [show, setShow] = useState(false);
  const offline = isAppError(error) && error.code === "network";
  return (
    <div className="empty">
      <XCircle size={32} />
      <h3>{offline ? "网络不可用" : title}</h3>
      <div className="small">{errorMessage(error)}</div>
      {isAppError(error) && error.detail && (
        <button className="btn btn-ghost btn-sm" onClick={() => setShow(!show)}>
          {show ? "隐藏技术详情" : "技术详情"}
        </button>
      )}
      {show && isAppError(error) && <pre className="mono small selectable" style={{ maxWidth: 560, whiteSpace: "pre-wrap", textAlign: "left" }}>{error.detail}</pre>}
      {onRetry && (
        <Button size="sm" onClick={onRetry}>
          <RefreshCw size={14} /> 重试
        </Button>
      )}
    </div>
  );
}

export function Notice({ kind = "info", children, title }: { kind?: "info" | "warn" | "danger" | "success"; children?: ReactNode; title?: ReactNode }) {
  const Icon = kind === "warn" ? AlertTriangle : kind === "danger" ? XCircle : kind === "success" ? CheckCircle2 : Info;
  return (
    <div className={`notice ${kind === "success" ? "info" : kind}`}>
      <Icon size={16} />
      <div className="grow">
        {title && <div style={{ fontWeight: 600 }}>{title}</div>}
        {children && <div className="small" style={{ marginTop: title ? 2 : 0 }}>{children}</div>}
      </div>
    </div>
  );
}

export function Progress({ value, indeterminate }: { value: number; indeterminate?: boolean }) {
  return (
    <div className={`progress ${indeterminate ? "indeterminate" : ""}`} role="progressbar" aria-valuenow={Math.round(value * 100)} aria-valuemin={0} aria-valuemax={100}>
      <div style={{ width: `${Math.max(0, Math.min(1, value)) * 100}%` }} />
    </div>
  );
}

export function Spinner({ label }: { label?: string }) {
  return (
    <div className="row subtle" style={{ padding: 16 }}>
      <span className="spinner" />
      {label && <span>{label}</span>}
    </div>
  );
}

export function SearchInput({ value, onChange, placeholder, autoFocus }: { value: string; onChange: (v: string) => void; placeholder?: string; autoFocus?: boolean }) {
  const inputRef = useRef<HTMLInputElement>(null);
  return (
    <div className="search grow">
      <SearchIcon size={14} />
      <input ref={inputRef} type="search" aria-label={placeholder ?? "搜索"} onKeyDown={(e) => { if (e.key === "Escape" && value) { e.preventDefault(); e.stopPropagation(); onChange(""); } }} className="input" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} autoFocus={autoFocus} spellCheck={false} />
      {value && <button type="button" className="search-clear btn btn-ghost btn-icon btn-sm" aria-label="清空搜索" onClick={() => { onChange(""); inputRef.current?.focus(); }}><X size={14} /></button>}
    </div>
  );
}

const iconColors = ["#3f8f5a", "#3d7bbd", "#a35fb8", "#c27a2c", "#b84a4a", "#3b9a9a", "#6c6fbf", "#8a8f3a"];
const builtinIcons: Record<string, string> = { grass: "#5a9e3e", stone: "#7d8288", diamond: "#3fb8c8", redstone: "#c43b3b", gold: "#d5a62b", ender: "#1f6f63" };

export function InstanceIcon({ inst, size = "md", data }: { inst: Pick<Instance, "name" | "icon" | "id" | "loader">; size?: "sm" | "md" | "lg"; data?: string | null }) {
  const cls = `inst-icon ${size === "md" ? "" : size}`;
  if (inst.icon === "custom" && data) {
    return (
      <div className={cls}>
        <img src={data} alt="" />
      </div>
    );
  }
  let hash = 0;
  for (const c of inst.id) hash = (hash * 31 + c.charCodeAt(0)) >>> 0;
  const bg = (inst.icon && builtinIcons[inst.icon]) || iconColors[hash % iconColors.length];
  // Vanilla instances always show "V"; others use the first letter of the name.
  const ch = inst.loader === "vanilla" ? "V" : ([...inst.name.trim()][0]?.toUpperCase() ?? "?");
  return (
    <div className={cls} style={{ background: bg }} aria-hidden>
      {ch}
    </div>
  );
}

export const builtinIconNames = Object.keys(builtinIcons);
export const builtinIconColor = builtinIcons;

/** Links always open in the system browser, never inside the launcher window. */
export function ExtLink({ href, children, className }: { href: string; children: ReactNode; className?: string }) {
  return (
    <a
      href={href}
      className={className}
      onClick={(e) => {
        e.preventDefault();
        if (/^https:\/\//.test(href)) void openUrl(href);
      }}
    >
      {children}
    </a>
  );
}
