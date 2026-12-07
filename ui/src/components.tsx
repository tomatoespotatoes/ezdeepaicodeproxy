/**
 * Primitives.
 *
 * Each one owns a single visual decision so pages stay declarative: a Pill
 * cannot pick its own colour, a Card cannot pick its own padding, a Sparkline
 * cannot pick its own curve. That is the gpui-styling rule applied to CSS.
 */

import { type ReactNode, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { formatCompact } from "./format";
import type { Toast } from "./hooks";

export type Tone = "ok" | "warn" | "danger" | "accent" | "idle";

export function Pill({
  tone = "idle",
  dot = false,
  children,
}: {
  tone?: Tone;
  dot?: boolean;
  children: ReactNode;
}) {
  return (
    <span className={`pill pill-${tone}`}>
      {dot ? <i className="dot" /> : null}
      {children}
    </span>
  );
}

export function LiveDot({ on, tone = "ok" }: { on: boolean; tone?: Tone }) {
  const colour = on ? `var(--${tone === "ok" ? "ok" : tone})` : "var(--text-muted)";
  return (
    <i
      className={on ? "dot dot-live" : "dot"}
      style={{ background: colour, color: colour }}
      aria-hidden="true"
    />
  );
}

export function Card({
  title,
  note,
  actions,
  children,
  className = "",
}: {
  title?: ReactNode;
  note?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`card ${className}`}>
      {title || actions ? (
        <header className="card-head">
          <div className="card-title">
            {typeof title === "string" ? <span className="card-heading">{title}</span> : title}
            {note ? <span className="label muted">{note}</span> : null}
          </div>
          {actions ? <div className="row">{actions}</div> : null}
        </header>
      ) : null}
      {children}
    </section>
  );
}

export function Field({
  label,
  ariaLabel,
  value,
  onChange,
  placeholder,
  width,
  password,
  onEnter,
  inputMode,
}: {
  label?: string;
  ariaLabel?: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  width?: number;
  password?: boolean;
  onEnter?: () => void;
  inputMode?: "text" | "numeric";
}) {
  const input = (
    <div className="field" style={width ? { width } : undefined}>
      <input
        type={password ? "password" : "text"}
        aria-label={label ? undefined : (ariaLabel ?? placeholder)}
        value={value}
        placeholder={placeholder}
        inputMode={inputMode}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && onEnter) onEnter();
        }}
      />
    </div>
  );
  if (!label) return input;
  return (
    <label className="field-label">
      <span className="caps">{label}</span>
      {input}
    </label>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
}: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (value: T) => void;
  ariaLabel: string;
}) {
  return (
    <div className="seg" role="group" aria-label={ariaLabel}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={value === option.value}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

/**
 * One line, an area, a muted grid and one accent dot on the newest bucket.
 *
 * With no traffic in the window it says so instead of drawing a flat line on
 * top of its own axis labels, which read as a broken chart.
 */
export function Spark({ values, label }: { values: number[]; label: string }) {
  const width = 600;
  const height = 56;
  const total = values.reduce((sum, value) => sum + value, 0);

  if (total === 0) {
    return <div className="spark-empty">{label}</div>;
  }

  const max = Math.max(1, ...values);
  const step = values.length > 1 ? width / (values.length - 1) : width;
  const points = values.map((value, index) => {
    const x = index * step;
    const y = height - (value / max) * (height - 10) - 3;
    return [x, y] as const;
  });

  const line = points
    .map(([x, y], index) => `${index === 0 ? "M" : "L"}${x.toFixed(1)} ${y.toFixed(1)}`)
    .join(" ");
  const area = `${line} L${width} ${height} L0 ${height} Z`;
  const head = points[points.length - 1];

  return (
    <svg
      className="spark"
      viewBox={`0 0 ${width} ${height}`}
      preserveAspectRatio="none"
      role="img"
      aria-label={label}
    >
      {[0.25, 0.5, 0.75].map((fraction) => (
        <line
          key={fraction}
          className="grid"
          x1={0}
          x2={width}
          y1={height * fraction}
          y2={height * fraction}
        />
      ))}
      <path className="area" d={area} />
      <path className="line" d={line} />
      <circle className="head" cx={head[0]} cy={head[1]} r={2.6} />
    </svg>
  );
}

export function Empty({
  title,
  hint,
  action,
}: {
  title: string;
  hint: string;
  action?: ReactNode;
}) {
  return (
    <div className="empty">
      <strong>{title}</strong>
      <span>{hint}</span>
      {action}
    </div>
  );
}

export function Skeleton({ rows = 3 }: { rows?: number }) {
  return (
    <div className="stack-sm" aria-hidden="true">
      {Array.from({ length: rows }, (_, index) => (
        <div
          key={index}
          className="skeleton"
          style={{ width: `${[100, 86, 68, 92, 74][index % 5]}%` }}
        />
      ))}
    </div>
  );
}

export function Metric({
  label,
  value,
  unit,
  note,
  tone,
}: {
  label: string;
  value: number | string;
  unit?: string;
  note?: ReactNode;
  tone?: Tone;
}) {
  return (
    <div className="card tile">
      <span className="caps">{label}</span>
      <div className="row" style={{ alignItems: "baseline", gap: 6 }}>
        <span
          className="metric"
          style={tone ? { color: `var(--${tone === "idle" ? "text" : tone})` } : undefined}
        >
          {typeof value === "number" ? formatCompact(value) : value}
        </span>
        {unit ? <span className="label muted">{unit}</span> : null}
      </div>
      {note ? <span className="tile-note">{note}</span> : null}
    </div>
  );
}

/** A quiet number in the stat strip. No card, no icon, no decoration. */
export function Stat({
  label,
  value,
  note,
  tone,
}: {
  label: string;
  value: string;
  note?: string;
  tone?: "warn";
}) {
  return (
    <div className="stat">
      <span className="caps">{label}</span>
      <span className="stat-value" data-tone={tone}>
        {value}
      </span>
      {note ? <span className="stat-note">{note}</span> : null}
    </div>
  );
}

/** A small state line: dot plus text, dimmed. Never a pill. */
export function StateNote({ children }: { children: ReactNode }) {
  return <span className="state-note">{children}</span>;
}

export function Toasts({ toasts, dismiss }: { toasts: Toast[]; dismiss: (id: number) => void }) {
  return (
    <div className="toast-stack" role="status" aria-live="polite">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={`toast ${toast.tone}`}
          onClick={() => dismiss(toast.id)}
          role="button"
          tabIndex={0}
          onKeyDown={(event) => {
            if (event.key === "Enter" || event.key === "Escape") dismiss(toast.id);
          }}
        >
          <div className="toast-row">
            <LiveDot on={toast.tone === "ok"} tone={toast.tone === "ok" ? "ok" : "danger"} />
            <span className="wrap">{toast.text}</span>
          </div>
          <div className="toast-time" />
        </div>
      ))}
    </div>
  );
}

export function Dialog({
  title,
  children,
  actions,
  onClose,
}: {
  title: string;
  children: ReactNode;
  actions: ReactNode;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    ref.current?.focus();
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return createPortal(
    <div className="scrim" onClick={onClose}>
      <div
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
        ref={ref}
        onClick={(event) => event.stopPropagation()}
      >
        <h1>{title}</h1>
        {children}
        <div className="row" style={{ justifyContent: "flex-end" }}>
          {actions}
        </div>
      </div>
    </div>,
    document.body,
  );
}

export function KV({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <dl className="kv">
      {rows.map(([key, value]) => (
        <div key={key} style={{ display: "contents" }}>
          <dt>{key}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}
