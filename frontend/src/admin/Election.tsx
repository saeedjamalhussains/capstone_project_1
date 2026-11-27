// One election: summary and controls, vote records (blocks), PBFT checking computers, result.

import { useEffect, useState, type FormEvent } from "react";
import {
  api,
  electionPath,
  type AdminClient,
  type Audit,
  type ChainView,
  type Election,
  type NodeState,
  type Results,
  type Validators,
} from "../shared/api";
import { formatTime, fromInput, plural, scheduleText, short, toInput } from "../shared/format";
import { useBusy, usePolling } from "../shared/hooks";
import { AsyncButton, Banner, ResultCard, StatusBadge, SubmitButton, attempt, type BannerState } from "../shared/ui";
import { useConfirm } from "../shared/confirm";
import { CsvField } from "../shared/csv";

type Tab = "summary" | "chain" | "validators" | "results";
const TABS: [Tab, string][] = [
  ["summary", "Summary"],
  ["chain", "Vote records"],
  ["validators", "Checking computers"],
  ["results", "Result"],
];
const STATE_LABELS: Record<NodeState, string> = { honest: "Working", crashed: "Switched off", byzantine: "Cheating" };

interface Props {
  id: string;
  client: AdminClient;
  initialMessage?: string;
  onTitle: (title: string) => void;
  onDeleted: () => void;
  onBack: () => void;
}

export function ElectionView({ id, client, initialMessage, onTitle, onDeleted, onBack }: Props) {
  const [tab, setTab] = useState<Tab>("summary");
  const [chain, setChain] = useState<ChainView | null>(null);
  const [audit, setAudit] = useState<Audit | null>(null);
  const [validators, setValidators] = useState<Validators | null>(null);
  const [results, setResults] = useState<Results | null>(null);
  const [message, setMessage] = useState<BannerState | null>(
    initialMessage ? { kind: "good", text: initialMessage } : null,
  );

  const refresh = async () => {
    const view = await api<ChainView>(electionPath(id, "chain"));
    setChain(view);
    onTitle(view.election.title);
    if (tab === "summary") {
      const [a, v] = await Promise.all([api<Audit>(electionPath(id, "audit")), client.validators(id)]);
      setAudit(a);
      setValidators(v);
    }
    if (tab === "validators") setValidators(await client.validators(id));
    if (tab === "results" && view.election.declared) setResults(await api<Results>(electionPath(id, "results")));
  };
  usePolling(refresh, 3000, [tab]);
  const reload = () => refresh().catch(() => {});

  const e = chain?.election;
  return (
    <section className="view enter">
      <button type="button" className="small" onClick={onBack}>
        ← All elections
      </button>
      <div className="row spread election-head">
        <div>
          <h2>{e?.title ?? "Loading…"}</h2>
          {e && (
            <div className="row">
              <StatusBadge label={e.label} />
              <span className="muted">{scheduleText(e)}</span>
            </div>
          )}
        </div>
        <nav className="tabs" role="tablist" aria-label="Election">
          {TABS.map(([name, label]) => (
            <button
              key={name}
              type="button"
              role="tab"
              aria-selected={tab === name}
              className={`tab${tab === name ? " active" : ""}`}
              onClick={() => setTab(name)}
            >
              {label}
            </button>
          ))}
        </nav>
      </div>

      {e && chain && (
        <div key={tab} className="panel active enter">
          {tab === "summary" && (
            <Summary
              election={e}
              chain={chain}
              audit={audit}
              validators={validators}
              client={client}
              message={message}
              setMessage={setMessage}
              reload={reload}
              onDeleted={onDeleted}
              onResults={() => setTab("results")}
            />
          )}
          {tab === "chain" && <Blocks id={id} chain={chain} />}
          {tab === "validators" && validators && (
            <ValidatorsPanel id={id} client={client} data={validators} setData={setValidators} />
          )}
          {tab === "results" && <ResultPanel election={e} results={results} client={client} reload={reload} />}
        </div>
      )}
    </section>
  );
}

// ---------- summary ----------

function Stat({ label, value, kind = "" }: { label: string; value: string | number; kind?: string }) {
  return (
    <div className={`stat ${kind}`}>
      <span className="value">{value}</span>
      <span className="muted">{label}</span>
    </div>
  );
}

interface SummaryProps {
  election: Election;
  chain: ChainView;
  audit: Audit | null;
  validators: Validators | null;
  client: AdminClient;
  message: BannerState | null;
  setMessage: (m: BannerState | null) => void;
  reload: () => Promise<void>;
  onDeleted: () => void;
  onResults: () => void;
}

function Summary(props: SummaryProps) {
  const { election: e, chain, audit, validators } = props;
  const working = validators?.nodes.filter((n) => n.state === "honest").length ?? 0;
  const safe = audit ? audit.chain_valid && audit.counts_consistent : null;

  return (
    <>
      {audit && validators && (
        <div className="stats">
          <Stat label="people on the voter list" value={e.voters} />
          <Stat label="people who have voted" value={audit.voters_marked_voted} />
          <Stat label="votes saved" value={audit.ballots_on_chain} />
          <Stat label="votes waiting to be saved" value={audit.pending} />
          <Stat label="blocks of votes" value={chain.height} />
          <Stat
            label="checking computers working"
            value={`${working}/${validators.nodes.length}`}
            kind={working >= validators.quorum ? "good" : "bad"}
          />
          <Stat label="voting codes in use" value={validators.active_tokens} />
        </div>
      )}
      <div className="card">
        <h3>Manage</h3>
        <Actions {...props} />
        <Banner value={props.message} />
      </div>
      <div className="card">
        <h3>Download</h3>
        <p className="hint">Save this election as a CSV file.</p>
        <div className="actions">
          <AsyncButton
            onClick={() => attempt(() => props.client.download(e.id, "summary"), props.setMessage, "Summary downloaded.")}
          >
            Download summary
          </AsyncButton>
          <AsyncButton
            onClick={() => attempt(() => props.client.download(e.id, "voters"), props.setMessage, "Voter list downloaded.")}
          >
            Download voter list
          </AsyncButton>
        </div>
      </div>
      {e.status !== "ended" && <Schedule {...props} />}
      {e.status === "draft" && <ReplaceVoters {...props} />}
      <div className="card">
        <h3>Details</h3>
        <dl className="summary">
          <dt>Candidates</dt>
          <dd>{e.candidates.join(", ")}</dd>
          <dt>Created</dt>
          <dd>{formatTime(e.created_at)}</dd>
          <dt>Election ID</dt>
          <dd>{e.id}</dd>
          <dt>Blockchain ID</dt>
          <dd>{short(chain.chain_id)}</dd>
          <dt>Safety check</dt>
          <dd>{safe === null ? "…" : safe ? "All good" : "PROBLEM FOUND"}</dd>
        </dl>
      </div>
    </>
  );
}

function Actions({ election: e, client, setMessage, reload, onDeleted, onResults }: SummaryProps) {
  const confirm = useConfirm();

  const run = async (action: string, done: string) => {
    await attempt(() => client.action(e.id, action), setMessage, done);
    await reload();
  };

  if (e.status === "draft") {
    return (
      <div className="actions">
        <AsyncButton
          className="primary"
          onClick={async (button) => {
            const ok = await confirm(button, {
              title: "Start voting now?",
              message: "Voters can start voting straight away. The voter list can't be changed after this.",
              confirm: "Start voting",
            });
            if (ok) await run("start", "Voting has started.");
          }}
        >
          Start voting now
        </AsyncButton>
        <AsyncButton
          className="danger"
          onClick={async (button) => {
            const ok = await confirm(button, {
              title: "Delete this election?",
              message: "It has not started yet, so no votes are lost. This can't be undone.",
              confirm: "Delete",
              danger: true,
            });
            if (ok && (await attempt(() => client.action(e.id, "delete"), setMessage))) onDeleted();
          }}
        >
          Delete this election
        </AsyncButton>
      </div>
    );
  }
  if (e.status === "open") {
    return (
      <div className="actions">
        <AsyncButton
          className="danger"
          onClick={async (button) => {
            const ok = await confirm(button, {
              title: "End voting now?",
              message: "Nobody will be able to vote after this. Waiting votes are saved first.",
              confirm: "End voting",
              danger: true,
            });
            if (ok) await run("end", "Voting has ended.");
          }}
        >
          End voting now
        </AsyncButton>
        {e.label === "ending" && (
          <span className="muted">
            The end time has passed. Waiting for enough checking computers to save the last votes.
          </span>
        )}
      </div>
    );
  }
  return (
    <div className="actions">
      <button type="button" className="primary" onClick={onResults}>
        {e.declared ? "See declared result" : "Declare result"}
      </button>
      <span className="muted">Voting has ended. This election is now read-only.</span>
    </div>
  );
}

function Schedule({ election: e, client, setMessage, reload }: SummaryProps) {
  const startEditable = e.status === "draft";
  const [start, setStart] = useState(toInput(e.starts_at));
  const [end, setEnd] = useState(toInput(e.ends_at));
  const [busy, run] = useBusy();

  // Refill the inputs only when the saved times change, so typing is never overwritten by a refresh.
  useEffect(() => {
    setStart(toInput(e.starts_at));
    setEnd(toInput(e.ends_at));
  }, [e.id, e.starts_at, e.ends_at, e.status]);

  const save = (startsAt: number | null, endsAt: number | null) =>
    run(async () => {
      await attempt(
        () => client.action(e.id, "schedule", { starts_at: startsAt, ends_at: endsAt }),
        setMessage,
        "Times saved.",
      );
      await reload();
    });

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void save(fromInput(start), fromInput(end));
  };

  return (
    <div className="card">
      <h3>Schedule</h3>
      <p className="muted">
        {startEditable
          ? "Optional. Voting starts and ends by itself at these times. You can still use the buttons above."
          : "Voting has started. You can still change or clear the end time."}
      </p>
      <form autoComplete="off" onSubmit={submit}>
        <div className="grid-2">
          <label>
            Start voting at{" "}
            <input
              type="datetime-local"
              value={start}
              disabled={!startEditable}
              onChange={(ev) => setStart(ev.target.value)}
            />
          </label>
          <label>
            End voting at <input type="datetime-local" value={end} onChange={(ev) => setEnd(ev.target.value)} />
          </label>
        </div>
        <div className="row">
          <SubmitButton busy={busy}>Save times</SubmitButton>
          <button
            type="button"
            disabled={busy}
            onClick={() => void save(startEditable ? null : fromInput(start), null)}
          >
            Clear times
          </button>
        </div>
      </form>
    </div>
  );
}

function ReplaceVoters({ election: e, client, setMessage, reload }: SummaryProps) {
  const [csv, setCsv] = useState("");
  const [busy, run] = useBusy();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => {
      const updated = await attempt(() => client.action<Election>(e.id, "voters", { voter_csv: csv }), setMessage);
      if (updated) {
        setCsv("");
        setMessage({ kind: "good", text: `New voter list saved: ${updated.voters} people.` });
      }
      await reload();
    });
  };

  return (
    <div className="card">
      <h3>Replace voter list</h3>
      <p className="muted">Only possible before voting starts.</p>
      <form autoComplete="off" onSubmit={submit}>
        <CsvField value={csv} onChange={setCsv} fileLabel="CSV file " rows={4} placeholder="voter_id,voter_name" />
        <SubmitButton busy={busy}>Upload new voter list</SubmitButton>
      </form>
    </div>
  );
}

// ---------- vote records ----------

function Blocks({ id, chain }: { id: string; chain: ChainView }) {
  const [audit, setAudit] = useState<Audit | null>(null);
  const [error, setError] = useState<BannerState | null>(null);
  const yes = (v: boolean) => (v ? "yes" : "no");
  const ok = audit && audit.chain_valid && audit.ballots_well_formed && audit.counts_consistent;

  return (
    <>
      <div className="card">
        <div className="row spread">
          <h3>Vote records</h3>
          <AsyncButton
            onClick={async () => {
              setError(null);
              setAudit((await attempt(() => api<Audit>(electionPath(id, "audit")), setError)) ?? null);
            }}
          >
            Check everything is safe
          </AsyncButton>
        </div>
        <p className="muted">
          Votes are stored in blocks. Each block is locked to the one before it, so any change is noticed. The votes
          inside are secret.
        </p>
        {error && (
          <div className="audit">
            <Banner value={error} />
          </div>
        )}
        {audit && (
          <div className="audit">
            <div className={ok ? "banner good" : "banner bad"}>{ok ? "Everything is safe." : "A problem was found."}</div>
            <div>
              No block has been changed, and every block was approved by at least 3 computers: {yes(audit.chain_valid)}
            </div>
            <div>Every stored vote is readable: {yes(audit.ballots_well_formed)}</div>
            <div>
              Votes saved ({audit.ballots_on_chain}) + waiting ({audit.pending}) = people who voted (
              {audit.voters_marked_voted}): {yes(audit.counts_consistent)}
            </div>
            <div className="muted">Check took {audit.audit_millis} ms</div>
          </div>
        )}
      </div>
      <div className="blocks">
        {chain.blocks.map((block) => (
          <article key={block.hash} className="block">
            <div className="row spread">
              <strong>{block.height === 0 ? "First block" : `Block ${block.height}`}</strong>
              <span className="muted">
                {block.height === 0 ? "Election details" : new Date(block.timestamp * 1000).toLocaleTimeString()}
              </span>
            </div>
            <div className="mono">fingerprint {short(block.hash)}</div>
            <div className="mono muted">linked to {short(block.prev_hash)}</div>
            {block.height === 0 ? (
              <div className="muted">Election details and the list of candidates</div>
            ) : (
              <>
                <div>{plural(block.ballots, "secret vote")}</div>
                <div className="signers">
                  <span className="muted">Approved by computers</span>
                  {[0, 1, 2, 3].map((v) => (
                    <span key={v} className={block.signers.includes(v) ? "badge on" : "badge"}>
                      {v + 1}
                    </span>
                  ))}
                </div>
              </>
            )}
          </article>
        ))}
      </div>
    </>
  );
}

// ---------- checking computers (PBFT validators) ----------

function ValidatorsPanel({
  id,
  client,
  data,
  setData,
}: {
  id: string;
  client: AdminClient;
  data: Validators;
  setData: (v: Validators) => void;
}) {
  const [status, setStatus] = useState("");
  const showError = (banner: BannerState) => setStatus(banner.text);

  let log = data.last_round.length ? data.last_round.join("\n") : "No check yet.";
  if (data.last_round_micros != null) log += `\n\nThis check took ${(data.last_round_micros / 1000).toFixed(2)} ms`;

  return (
    <>
      <div className="card">
        <h3>Checking computers</h3>
        <p className="muted">
          {data.nodes.length} computers check every block of votes. At least {data.quorum} must agree before it is
          saved, so votes are still saved if {data.faults_tolerated} computer stops or cheats. If 2 fail, saving pauses
          until they are fixed.
        </p>
        <div className="nodes">
          {data.nodes.map((node) => (
            <div key={node.id} className={`node ${node.state}`}>
              <strong>Computer {node.id + 1}</strong>
              <span className="state">{STATE_LABELS[node.state]}</span>
              <span className="muted">Has {plural(node.height, "block")}</span>
              <div className="row">
                {(["honest", "crashed", "byzantine"] as NodeState[]).map((state) => (
                  <AsyncButton
                    key={state}
                    className={state === node.state ? "small selected" : "small"}
                    aria-pressed={state === node.state}
                    onClick={async () => {
                      const view = await attempt(
                        () => client.action<Validators>(id, `validators/${node.id}`, { state }),
                        showError,
                      );
                      if (view) setData(view);
                    }}
                  >
                    {STATE_LABELS[state]}
                  </AsyncButton>
                ))}
              </div>
            </div>
          ))}
        </div>
        <div className="row">
          <AsyncButton
            onClick={async () => {
              const sealed = await attempt(
                () => client.action<{ committed_height: number | null }>(id, "seal"),
                showError,
              );
              if (!sealed) return;
              setStatus(
                sealed.committed_height
                  ? `Saved as block ${sealed.committed_height}.`
                  : "Nothing saved: no votes are waiting, or not enough computers are working.",
              );
              setData(await client.validators(id));
            }}
          >
            Save waiting votes now
          </AsyncButton>
          <span className="muted">{status}</span>
        </div>
      </div>
      <div className="card">
        <h3>What happened in the last check</h3>
        <pre className="log">{log}</pre>
      </div>
    </>
  );
}

// ---------- result ----------

function ResultPanel({
  election: e,
  results,
  client,
  reload,
}: {
  election: Election;
  results: Results | null;
  client: AdminClient;
  reload: () => Promise<void>;
}) {
  const confirm = useConfirm();
  const [error, setError] = useState<BannerState | null>(null);

  return (
    <div className="card">
      <h3>Result</h3>
      <p className="muted">
        Vote counts for each candidate are never shown. Declaring the result reveals only the winner and how many votes
        they won by, to everyone.
      </p>
      <div className="actions">
        {e.status !== "ended" && <span className="muted">End voting first. Then you can declare the result.</span>}
        {e.status === "ended" && !e.declared && (
          <AsyncButton
            className="primary"
            onClick={async (button) => {
              const ok = await confirm(button, {
                title: "Declare the result?",
                message: "Everyone will see the winner and how many votes they won by. This can't be undone.",
                confirm: "Declare",
              });
              if (!ok) return;
              setError(null);
              await attempt(() => client.action(e.id, "declare"), setError);
              await reload();
            }}
          >
            Declare result
          </AsyncButton>
        )}
        {e.declared && <div className="status open">Result declared</div>}
      </div>
      <div className="results">
        <Banner value={error} />
        {e.declared && results && <ResultCard data={results} />}
      </div>
    </div>
  );
}
