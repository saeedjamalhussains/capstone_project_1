// Voter panel: choose an election → details → voting code → vote → receipt.
// No admin functions live here.

import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  api,
  electionPath,
  errorMessage,
  listElections,
  type Election,
  type Results,
  type VerifyResponse,
  type VoteResponse,
} from "../shared/api";
import { formatTime } from "../shared/format";
import { useBusy, usePolling } from "../shared/hooks";
import { AsyncButton, Banner, ResultCard, StatusBadge, SubmitButton, Topbar, attempt, type BannerState } from "../shared/ui";
import { ReceiptLookup, describeReceipt } from "../shared/receipt";

type View = { name: "picker" } | { name: "booth"; election: Election } | { name: "ended"; election: Election };

export function VoterApp() {
  const [view, setView] = useState<View>({ name: "picker" });

  const go = (next: View) => {
    setView(next);
    window.scrollTo({ top: 0 });
  };
  const back = () => go({ name: "picker" });

  return (
    <>
      <Topbar title="TSBTChain Voting Booth" subtitle={view.name === "picker" ? "Choose your election" : view.election.title}>
        <span className="pill voter">Voter</span>
      </Topbar>
      <main>
        {view.name === "picker" && (
          <Picker
            onVote={(election) => go({ name: "booth", election })}
            onResult={(election) => go({ name: "ended", election })}
          />
        )}
        {view.name === "booth" && <Booth key={view.election.id} election={view.election} onBack={back} />}
        {view.name === "ended" && <EndedView key={view.election.id} election={view.election} onBack={back} />}
        <ReceiptLookup />
      </main>
    </>
  );
}

// ---------- election picker ----------

const ORDER: Record<string, number> = { open: 0, scheduled: 1, ending: 2, ended: 3 };

function Picker({ onVote, onResult }: { onVote: (e: Election) => void; onResult: (e: Election) => void }) {
  const [elections, setElections] = useState<Election[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  usePolling(async () => {
    try {
      const { elections } = await listElections();
      setElections(elections.filter((e) => e.label !== "draft").sort((a, b) => ORDER[a.label] - ORDER[b.label]));
      setError(null);
    } catch (err) {
      setError(errorMessage(err));
    }
  }, 5000);

  return (
    <section className="enter">
      <div className="card">
        <h2>Choose your election</h2>
        <p className="muted">Pick the election you want to vote in.</p>
        <div className="election-list">
          {error && <p className="muted">Could not load elections: {error}</p>}
          {!error && elections?.length === 0 && <p className="muted">There are no elections right now.</p>}
          {!error &&
            elections?.map((e) => <ElectionCard key={e.id} election={e} onVote={onVote} onResult={onResult} />)}
        </div>
      </div>
    </section>
  );
}

function ElectionCard({
  election: e,
  onVote,
  onResult,
}: {
  election: Election;
  onVote: (e: Election) => void;
  onResult: (e: Election) => void;
}) {
  let note: string;
  let action = null;
  if (e.label === "open") {
    note = e.ends_at ? `Voting closes ${formatTime(e.ends_at)}` : "Voting is open now";
    action = (
      <button type="button" className="primary" onClick={() => onVote(e)}>
        Vote in this election
      </button>
    );
  } else if (e.label === "scheduled") {
    note = `Voting opens ${e.starts_at ? formatTime(e.starts_at) : "soon"}`;
  } else if (e.label === "ending") {
    note = "Voting has ended. Votes are being saved.";
  } else if (e.declared) {
    note = "The result has been declared.";
    action = (
      <button type="button" onClick={() => onResult(e)}>
        See result
      </button>
    );
  } else {
    note = "Voting has ended. The result has not been declared yet.";
  }
  return (
    <article className={`election ${e.label}`}>
      <div className="row spread">
        <strong>{e.title}</strong>
        <StatusBadge label={e.label} />
      </div>
      <div className="muted">{e.candidates.join(" · ")}</div>
      <div className="row spread">
        <span className="muted">{note}</span>
        {action}
      </div>
    </article>
  );
}

// ---------- declared result ----------

function EndedView({ election, onBack }: { election: Election; onBack: () => void }) {
  const [result, setResult] = useState<Results | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api<Results>(electionPath(election.id, "results")).then(setResult, (err) => setError(errorMessage(err)));
  }, [election.id]);

  return (
    <section className="card enter">
      <div className="row spread">
        <h2>{election.title}</h2>
        <button type="button" className="back small" onClick={onBack}>
          ← All elections
        </button>
      </div>
      <p className="muted">Voting has ended. The declared result:</p>
      <div className="results">
        {result && <ResultCard data={result} />}
        {error && <p className="muted">{error}</p>}
      </div>
    </section>
  );
}

// ---------- the booth ----------

type Stage =
  | { name: "verify"; notice: BannerState | null }
  | { name: "token"; token: string; expiresIn: number }
  | { name: "ballot"; deadline: number }
  | { name: "receipt"; receipt: string };

const STEPS = ["Your details", "Voting code", "Vote", "Done"];
const STEP_OF: Record<Stage["name"], number> = { verify: 1, token: 2, ballot: 3, receipt: 4 };

function Booth({ election, onBack }: { election: Election; onBack: () => void }) {
  const [stage, setStage] = useState<Stage>({ name: "verify", notice: null });
  const expired = () =>
    setStage({
      name: "verify",
      notice: { kind: "warn", text: "Your voting code ran out of time. Enter your details again to get a new one." },
    });
  const current = STEP_OF[stage.name];

  return (
    <section className="enter">
      <div className="row spread booth-head">
        <ol className="steps" aria-label="Progress">
          {STEPS.map((label, i) => {
            const n = i + 1;
            const cls = n === current ? "current" : n < current ? "done" : "";
            return (
              <li key={label} data-n={n} className={cls} aria-current={n === current ? "step" : undefined}>
                {label}
              </li>
            );
          })}
        </ol>
        <button type="button" className="back small" onClick={onBack}>
          ← Change election
        </button>
      </div>

      {stage.name === "verify" && (
        <VerifyStage
          election={election}
          notice={stage.notice}
          onToken={(token, expiresIn) => setStage({ name: "token", token, expiresIn })}
        />
      )}
      {stage.name === "token" && (
        <TokenStage
          token={stage.token}
          expiresIn={stage.expiresIn}
          onExpired={expired}
          onNext={(deadline) => setStage({ name: "ballot", deadline })}
        />
      )}
      {stage.name === "ballot" && (
        <BallotStage
          election={election}
          deadline={stage.deadline}
          onExpired={expired}
          onVoted={(receipt) => setStage({ name: "receipt", receipt })}
        />
      )}
      {stage.name === "receipt" && <ReceiptStage receipt={stage.receipt} onFinish={onBack} />}
    </section>
  );
}

function VerifyStage({
  election,
  notice,
  onToken,
}: {
  election: Election;
  notice: BannerState | null;
  onToken: (token: string, expiresIn: number) => void;
}) {
  const [voterId, setVoterId] = useState("");
  const [voterName, setVoterName] = useState("");
  const [result, setResult] = useState<BannerState | null>(notice);
  const [busy, run] = useBusy();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => {
      const data = await attempt(
        () =>
          api<VerifyResponse>(electionPath(election.id, "verify"), {
            body: { voter_id: voterId, voter_name: voterName },
          }),
        setResult,
      );
      if (data?.verified === "yes") onToken(data.token, data.expires_in);
      else if (data) setResult({ kind: "bad", text: "No match. Please check your voter ID and name and try again." });
    });
  };

  return (
    <div className="card enter">
      <h2>Enter your details</h2>
      <p className="muted">Type your voter ID and your name as they appear on the voter list for this election.</p>
      <form autoComplete="off" onSubmit={submit}>
        <label>
          Voter ID{" "}
          <input
            value={voterId}
            onChange={(e) => setVoterId(e.target.value)}
            required
            maxLength={64}
            spellCheck={false}
            autoCapitalize="characters"
            autoFocus
          />
        </label>
        <label>
          Full name{" "}
          <input
            value={voterName}
            onChange={(e) => setVoterName(e.target.value)}
            required
            maxLength={128}
            spellCheck={false}
            autoCapitalize="words"
          />
        </label>
        <SubmitButton busy={busy} className="primary">
          Check my details
        </SubmitButton>
      </form>
      <Banner value={result} />
    </div>
  );
}

/** Seconds left until `deadline` (ms), ticking every second; calls `onExpired` once at zero. */
function useCountdown(deadline: number, onExpired: () => void): number {
  const [left, setLeft] = useState(() => Math.max(0, Math.round((deadline - Date.now()) / 1000)));
  const expired = useRef(onExpired);
  expired.current = onExpired;
  useEffect(() => {
    const tick = () => {
      const seconds = Math.max(0, Math.round((deadline - Date.now()) / 1000));
      setLeft(seconds);
      if (seconds === 0) {
        clearInterval(timer);
        expired.current();
      }
    };
    const timer = setInterval(tick, 1000);
    tick();
    return () => clearInterval(timer);
  }, [deadline]);
  return left;
}

function TokenStage({
  token,
  expiresIn,
  onExpired,
  onNext,
}: {
  token: string;
  expiresIn: number;
  onExpired: () => void;
  onNext: (deadline: number) => void;
}) {
  const [deadline] = useState(() => Date.now() + expiresIn * 1000);
  const left = useCountdown(deadline, onExpired);
  const bar = useRef<HTMLSpanElement>(null);
  const first = useRef(true);

  // The meter starts full with no transition, then shrinks smoothly each second.
  useEffect(() => {
    const node = bar.current;
    if (!node) return;
    node.style.transition = first.current ? "none" : "";
    node.style.transform = `scaleX(${left / expiresIn})`;
    first.current = false;
  }, [left, expiresIn]);

  return (
    <div className="card enter">
      <h2>Your voting code</h2>
      <p className="muted">Remember this 7-digit code. You need it on the next screen. It works only once.</p>
      <div className="token" aria-live="polite">
        {[...token].map((digit, i) => (
          <span key={i} className="digit">
            {digit}
          </span>
        ))}
      </div>
      <p className="countdown">
        <span className="muted">Time left to use it</span>
        <strong>
          {Math.floor(left / 60)}:{String(left % 60).padStart(2, "0")}
        </strong>
      </p>
      <div className={`meter${left <= 30 ? " low" : ""}`} aria-hidden="true">
        <span ref={bar} />
      </div>
      {/* The code is not passed on: the voter types it from memory on the next screen. */}
      <button type="button" className="primary" onClick={() => onNext(deadline)}>
        I remember it — next
      </button>
    </div>
  );
}

function BallotStage({
  election,
  deadline,
  onExpired,
  onVoted,
}: {
  election: Election;
  deadline: number;
  onExpired: () => void;
  onVoted: (receipt: string) => void;
}) {
  const [code, setCode] = useState("");
  const [choice, setChoice] = useState<number | null>(null);
  const [result, setResult] = useState<BannerState | null>(null);
  const [busy, run] = useBusy();
  useCountdown(deadline, onExpired);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (choice === null) return;
    void run(async () => {
      const data = await attempt(
        () => api<VoteResponse>(electionPath(election.id, "vote"), { body: { token: code, choice } }),
        setResult,
      );
      if (data) onVoted(data.receipt);
    });
  };

  return (
    <div className="card enter">
      <h2>Cast your vote</h2>
      <form autoComplete="off" onSubmit={submit}>
        <label>
          Your 7-digit voting code
          <input
            className="code-input"
            value={code}
            onChange={(e) => setCode(e.target.value.replace(/\D/g, "").slice(0, 7))}
            required
            inputMode="numeric"
            pattern="[0-9]{7}"
            spellCheck={false}
            placeholder="•••••••"
            autoFocus
          />
        </label>
        <fieldset>
          <legend>Pick one</legend>
          {election.candidates.map((name, index) => (
            <label key={name} className="choice">
              <input
                type="radio"
                name="choice"
                value={index}
                required
                checked={choice === index}
                onChange={() => setChoice(index)}
              />
              <span>{name}</span>
            </label>
          ))}
        </fieldset>
        <SubmitButton busy={busy} className="primary">
          Submit my vote
        </SubmitButton>
      </form>
      <Banner value={result} />
    </div>
  );
}

function ReceiptStage({ receipt, onFinish }: { receipt: string; onFinish: () => void }) {
  const [status, setStatus] = useState<BannerState | null>(null);
  return (
    <div className="card enter">
      <h2>Thank you — your vote is saved</h2>
      <p className="muted">
        Nobody can see who you voted for. Keep this receipt number if you want to check later that your vote was
        counted.
      </p>
      <code className="receipt">{receipt}</code>
      <div className="row">
        <AsyncButton onClick={async () => setStatus(await describeReceipt(receipt))}>Check my vote</AsyncButton>
        <button type="button" className="primary" onClick={onFinish}>
          Finish
        </button>
      </div>
      <Banner value={status} />
    </div>
  );
}
