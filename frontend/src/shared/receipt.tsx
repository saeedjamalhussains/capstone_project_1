import { useState, type FormEvent } from "react";
import { api, type Receipt } from "./api";
import { useBusy } from "./hooks";
import { Banner, SubmitButton, attempt, type BannerState } from "./ui";

export async function describeReceipt(id: string): Promise<BannerState> {
  let failure: BannerState | null = null;
  const data = await attempt(
    () => api<Receipt>(`/api/receipt/${encodeURIComponent(id.trim())}`),
    (banner) => (failure = banner),
  );
  if (!data) return failure!;
  if (data.status === "on_chain") {
    return {
      kind: "good",
      text: `Your vote in "${data.election}" is safely stored on the blockchain (block ${data.height}).`,
    };
  }
  if (data.status === "pending") {
    return { kind: "warn", text: `Your vote in "${data.election}" is received and will be stored in a few seconds.` };
  }
  return { kind: "bad", text: "No vote found with this receipt number." };
}

/** Anyone can check a vote with its receipt number. */
export function ReceiptLookup() {
  const [id, setId] = useState("");
  const [status, setStatus] = useState<BannerState | null>(null);
  const [busy, run] = useBusy();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => setStatus(await describeReceipt(id)));
  };

  return (
    <div className="card">
      <h3>Check a vote with its receipt number</h3>
      <form className="row" autoComplete="off" onSubmit={submit}>
        <input
          value={id}
          onChange={(e) => setId(e.target.value)}
          placeholder="Paste the receipt number"
          maxLength={64}
          spellCheck={false}
          aria-label="Receipt number"
        />
        <SubmitButton busy={busy}>Check</SubmitButton>
      </form>
      <Banner value={status} />
    </div>
  );
}
