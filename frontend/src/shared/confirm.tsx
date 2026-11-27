import { createContext, useCallback, useContext, useRef, useState, type ReactNode } from "react";

export interface ConfirmOptions {
  title: string;
  message: string;
  confirm: string;
  danger?: boolean;
}

type ConfirmFn = (trigger: HTMLElement | null, options: ConfirmOptions) => Promise<boolean>;

const ConfirmContext = createContext<ConfirmFn | null>(null);

export function useConfirm(): ConfirmFn {
  const confirm = useContext(ConfirmContext);
  if (!confirm) throw new Error("useConfirm must be used inside <ConfirmProvider>");
  return confirm;
}

/**
 * Asks before an action that cannot be undone. The sheet grows from the button that opened it,
 * dims the page behind it, and closes with Escape or Cancel. Cancel is focused by default.
 */
export function ConfirmProvider({ children }: { children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const pending = useRef<{ resolve: (answer: boolean) => void; trigger: HTMLElement | null } | null>(null);
  const [options, setOptions] = useState<ConfirmOptions | null>(null);
  const [closing, setClosing] = useState(false);
  const [origin, setOrigin] = useState<string | undefined>();

  const confirm = useCallback<ConfirmFn>((trigger, opts) => {
    pending.current?.resolve(false);
    if (trigger) {
      const box = trigger.getBoundingClientRect();
      const width = Math.min(416, window.innerWidth - 32);
      const x = box.left + box.width / 2 - (window.innerWidth - width) / 2;
      setOrigin(`${Math.round(x)}px ${box.top < window.innerHeight / 2 ? "top" : "bottom"}`);
    }
    setOptions(opts);
    return new Promise<boolean>((resolve) => {
      pending.current = { resolve, trigger };
      queueMicrotask(() => {
        dialog.current?.showModal();
        cancelButton.current?.focus();
      });
    });
  }, []);

  const finish = (answer: boolean) => {
    const current = pending.current;
    if (!current) return;
    pending.current = null;
    setClosing(true);
    setTimeout(() => {
      setClosing(false);
      dialog.current?.close();
      current.trigger?.focus();
    }, 180);
    current.resolve(answer);
  };

  return (
    <ConfirmContext.Provider value={confirm}>
      {children}
      <dialog
        ref={dialog}
        className={`sheet${closing ? " closing" : ""}`}
        style={origin ? { transformOrigin: origin } : undefined}
        onCancel={(event) => {
          event.preventDefault();
          finish(false);
        }}
      >
        <h2>{options?.title}</h2>
        <p>{options?.message}</p>
        <div className="row">
          <button type="button" ref={cancelButton} onClick={() => finish(false)}>
            Cancel
          </button>
          <button type="button" className={options?.danger ? "danger" : "primary"} onClick={() => finish(true)}>
            {options?.confirm}
          </button>
        </div>
      </dialog>
    </ConfirmContext.Provider>
  );
}
