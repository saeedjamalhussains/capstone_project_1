import type { ButtonHTMLAttributes, ReactNode } from "react";
import { errorMessage, type ElectionLabel, type Results } from "./api";
import { STATUS_TEXT } from "./format";
import { useBusy, useScrolled } from "./hooks";

export type BannerKind = "good" | "bad" | "warn";
export interface BannerState {
  kind: BannerKind;
  text: string;
}

/**
 * Runs an API call. A failure is shown as a red banner (and gives `undefined`); on success the
 * optional `success` text is shown as a green one. Every form and button uses this.
 */
export async function attempt<T>(
  task: () => Promise<T>,
  show: (banner: BannerState) => void,
  success?: string,
): Promise<T | undefined> {
  try {
    const value = await task();
    if (success) show({ kind: "good", text: success });
    return value;
  } catch (err) {
    show({ kind: "bad", text: errorMessage(err) });
    return undefined;
  }
}

export function Banner({ value, alert = false }: { value: BannerState | null; alert?: boolean }) {
  if (!value) return null;
  // Keyed by text so a new message replays the arrival animation.
  return (
    <div key={`${value.kind}:${value.text}`} className={`banner ${value.kind}`} role={alert ? "alert" : "status"}>
      {value.text}
    </div>
  );
}

const LinkMark = () => (
  <span className="mark" aria-hidden="true">
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7" />
      <path d="M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7" />
    </svg>
  </span>
);

export function Topbar({ title, subtitle, children }: { title: string; subtitle: string; children?: ReactNode }) {
  const scrolled = useScrolled();
  return (
    <header className={`topbar${scrolled ? " scrolled" : ""}`}>
      <div className="brand">
        <LinkMark />
        <div>
          <h1>{title}</h1>
          <p className="muted">{subtitle}</p>
        </div>
      </div>
      {children}
    </header>
  );
}

export function StatusBadge({ label }: { label: ElectionLabel }) {
  return <span className={`status ${label}`}>{STATUS_TEXT[label] ?? label}</span>;
}

type AsyncButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onClick"> & {
  onClick: (button: HTMLButtonElement) => Promise<unknown>;
};

/** A button that shows a spinner and ignores clicks while its async action runs. */
export function AsyncButton({ onClick, className = "", disabled, ...rest }: AsyncButtonProps) {
  const [busy, run] = useBusy();
  return (
    <button
      type="button"
      {...rest}
      className={`${className}${busy ? " busy" : ""}`.trim()}
      disabled={disabled || busy}
      onClick={(event) => {
        const button = event.currentTarget;
        void run(() => onClick(button));
      }}
    />
  );
}

/** Submit button for a form whose handler is wrapped in `useBusy`. */
export function SubmitButton({ busy, className = "", children }: { busy: boolean; className?: string; children: ReactNode }) {
  return (
    <button type="submit" className={`${className}${busy ? " busy" : ""}`.trim()} disabled={busy}>
      {children}
    </button>
  );
}

/** The declared result: only who won and by how many votes. */
export function ResultCard({ data }: { data: Results }) {
  return (
    <div className="declared">
      {data.outcome === "winner" && (
        <>
          <div className="trophy">🏆</div>
          <div className="muted">Winner</div>
          <div className="winner">{data.winner}</div>
          <div className="margin">Won by {data.margin} vote{data.margin === 1 ? "" : "s"}</div>
        </>
      )}
      {data.outcome === "tie" && (
        <>
          <div className="trophy">🤝</div>
          <div className="winner">It's a tie</div>
          <div className="margin">Between {data.tied.join(" and ")}</div>
        </>
      )}
      {data.outcome === "no_votes" && <div className="winner">No votes were cast</div>}
    </div>
  );
}
