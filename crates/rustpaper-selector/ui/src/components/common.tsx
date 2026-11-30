import { useEffect, useRef, useState, type ReactNode } from "react";
import { useToast } from "../store/toast";

const BADGE: Record<string, string> = {
  scene: "bg-accent text-ink",
  video: "bg-green text-ink",
  web: "bg-yellow text-ink",
  questionable: "bg-red text-ink",
  mature: "bg-red text-ink",
};

export function Badge({ children }: { children: string }) {
  return (
    <span
      className={`inline-block rounded px-1.5 py-0.5 text-[0.65rem] uppercase tracking-wide ${BADGE[children] ?? "bg-surface text-fg"}`}
    >
      {children}
    </span>
  );
}

/// "Scene", "Video", "Web" (the kinds as the grid and the panel name them).
export const kindName = (kind: string) => (kind === "unknown" ? "Other" : kind[0].toUpperCase() + kind.slice(1));

type Variant = "primary" | "secondary" | "danger" | "confirm";
const VARIANT: Record<Variant, string> = {
  primary: "bg-accent text-ink font-semibold",
  secondary: "border border-edge text-fg hover:bg-card",
  danger: "border border-edge text-red hover:bg-card",
  confirm: "bg-red text-ink font-semibold",
};

export function Button({
  variant = "primary",
  className = "",
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant }) {
  return (
    <button
      {...props}
      className={`h-9 cursor-pointer rounded-lg px-3.5 text-sm disabled:cursor-default disabled:opacity-50 ${VARIANT[variant]} ${className}`}
    />
  );
}

/// Destructive action in two clicks: the first arms it for 4 s.
export function ConfirmButton({
  label,
  confirmLabel = "Click to confirm",
  busyLabel,
  onConfirm,
  className = "",
}: {
  label: string;
  confirmLabel?: string;
  busyLabel: string;
  onConfirm: () => Promise<unknown>;
  className?: string;
}) {
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const click = async () => {
    if (!armed) {
      setArmed(true);
      timer.current = setTimeout(() => setArmed(false), 4000);
      return;
    }
    clearTimeout(timer.current);
    setBusy(true);
    try {
      await onConfirm();
    } finally {
      setBusy(false);
      setArmed(false);
    }
  };
  return (
    <Button variant={armed ? "confirm" : "danger"} disabled={busy} onClick={click} className={className}>
      {busy ? busyLabel : armed ? confirmLabel : label}
    </Button>
  );
}

/// An on/off setting (a real switch: Space and Enter toggle it).
export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (on: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`flex h-6 w-11 flex-none cursor-pointer items-center rounded-full p-0.5 transition-colors disabled:cursor-default disabled:opacity-40 ${checked ? "justify-end bg-accent" : "justify-start bg-edge"}`}
    >
      <span className={`size-5 rounded-full ${checked ? "bg-ink" : "bg-fg"}`} />
    </button>
  );
}

/// A choice among a few options, side by side.
export function Segmented<T extends string | number>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: [T, string][];
  onChange: (v: T) => void;
  label: string;
}) {
  return (
    <div role="radiogroup" aria-label={label} className="flex flex-wrap rounded-lg bg-bg p-0.5">
      {options.map(([v, text]) => (
        <button
          key={String(v)}
          type="button"
          role="radio"
          aria-checked={v === value}
          onClick={() => onChange(v)}
          className={`h-8 cursor-pointer rounded-md px-3 text-sm font-medium ${v === value ? "bg-card text-fg" : "text-sub hover:text-fg"}`}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

/// The top of a page; its empty parts drag the (undecorated) window.
export function PageHeader({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div data-tauri-drag-region className="flex flex-wrap items-center gap-3 px-6 pt-5 pb-4 select-none">
      <h1 data-tauri-drag-region className="m-0 text-[1.35rem] font-semibold">
        {title}
      </h1>
      <span data-tauri-drag-region className="flex-1 self-stretch" />
      {children}
    </div>
  );
}

/// A group of settings: a title, what they do, and their rows in a card.
export function Section({ title, note, children }: { title: string; note: string; children: ReactNode }) {
  return (
    <section className="mb-8">
      <h2 className="m-0 text-[1.05rem] font-semibold">{title}</h2>
      <p className="mt-1 mb-3 text-[0.8rem] leading-relaxed text-sub">{note}</p>
      <div className="divide-y divide-line rounded-xl border border-line bg-bar">{children}</div>
    </section>
  );
}

/// One setting: its name and hint, the control on the right (below on a
/// narrow window).
export function SettingRow({ label, hint, children }: { label: string; hint: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-x-6 gap-y-2 px-4 py-3.5">
      <div className="min-w-0 flex-[1_1_260px]">
        <div className="text-sm font-medium">{label}</div>
        <div className="mt-0.5 text-[0.78rem] leading-snug text-sub">{hint}</div>
      </div>
      <div className="flex-none">{children}</div>
    </div>
  );
}

export function Toast() {
  const message = useToast((s) => s.message);
  return (
    <div
      role="status"
      className={`pointer-events-none fixed bottom-4 left-1/2 -translate-x-1/2 rounded-lg bg-accent px-4 py-2 text-sm text-ink transition-opacity ${message ? "opacity-100" : "opacity-0"}`}
    >
      {message}
    </div>
  );
}

export function Thumb({ src, className = "" }: { src: string | null; className?: string }) {
  return src ? (
    <img src={src} alt="" loading="lazy" referrerPolicy="no-referrer" className={`block aspect-video w-full bg-card object-cover ${className}`} />
  ) : (
    <div className={`grid aspect-video w-full place-items-center bg-card text-xs text-sub ${className}`}>no preview</div>
  );
}

export function Card({ children }: { children: ReactNode }) {
  return <div className="overflow-hidden rounded-xl border border-line bg-bar">{children}</div>;
}

export const field =
  "h-9 rounded-lg border border-line bg-bar px-2.5 text-sm text-fg outline-none focus:border-accent";
