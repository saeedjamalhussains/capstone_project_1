// Admin panel: create and manage elections. The admin key is kept only in React state
// (this page's memory) and is never written to storage.

import { useState, type FormEvent } from "react";
import {
  ApiError,
  adminClient,
  errorMessage,
  listElections,
  type AdminClient,
  type AdminLogin,
  type Election,
} from "../shared/api";
import { fromInput, scheduleText } from "../shared/format";
import { useBusy, usePolling } from "../shared/hooks";
import { Banner, StatusBadge, SubmitButton, Topbar, attempt, type BannerState } from "../shared/ui";
import { CsvField } from "../shared/csv";
import { ElectionView } from "./Election";

type View = { name: "list" } | { name: "new" } | { name: "election"; id: string; message?: string };
const VIEW_TITLE = { list: "All elections", new: "New election", election: "Election" };

export function AdminApp() {
  const [client, setClient] = useState<AdminClient | null>(null);
  const [view, setView] = useState<View>({ name: "list" });
  const [pageTitle, setPageTitle] = useState<string | null>(null);

  const go = (next: View) => {
    setView(next);
    setPageTitle(null);
    window.scrollTo({ top: 0 });
  };

  const logOut = () => {
    setClient(null);
    go({ name: "list" });
  };

  return (
    <>
      <Topbar title="TSBTChain Admin" subtitle={client ? (pageTitle ?? VIEW_TITLE[view.name]) : "For election staff"}>
        <div className="row">
          {client && (
            <nav className="tabs" aria-label="Admin">
              <button
                type="button"
                className={`tab${view.name !== "new" ? " active" : ""}`}
                onClick={() => go({ name: "list" })}
              >
                All elections
              </button>
              <button
                type="button"
                className={`tab${view.name === "new" ? " active" : ""}`}
                onClick={() => go({ name: "new" })}
              >
                New election
              </button>
              <button type="button" className="tab" onClick={logOut}>
                Log out
              </button>
            </nav>
          )}
          <span className="pill admin">Admin</span>
        </div>
      </Topbar>
      <main>
        {!client ? (
          <Login onLogin={(login) => setClient(adminClient(login))} />
        ) : (
          <>
            <LockoutBanner client={client} viewKey={view.name === "election" ? view.id : view.name} />
            {view.name === "list" && (
              <ElectionList onNew={() => go({ name: "new" })} onOpen={(id) => go({ name: "election", id })} />
            )}
            {view.name === "new" && (
              <NewElection
                client={client}
                onCancel={() => go({ name: "list" })}
                onCreated={(e) => go({ name: "election", id: e.id, message: `"${e.title}" was created as a draft.` })}
              />
            )}
            {view.name === "election" && (
              <ElectionView
                key={view.id}
                id={view.id}
                client={client}
                initialMessage={view.message}
                onTitle={setPageTitle}
                onDeleted={() => go({ name: "list" })}
                onBack={() => go({ name: "list" })}
              />
            )}
          </>
        )}
      </main>
    </>
  );
}

function Login({ onLogin }: { onLogin: (login: AdminLogin) => void }) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [result, setResult] = useState<BannerState | null>(null);
  const [busy, run] = useBusy();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => {
      try {
        const login = { username, password };
        await adminClient(login).check();
        onLogin(login);
      } catch (err) {
        const text = err instanceof ApiError && err.status === 401 ? "Wrong username or password. Please try again." : errorMessage(err);
        setResult({ kind: "bad", text });
      }
    });
  };

  return (
    <section className="card narrow enter">
      <h2>For election staff only</h2>
      <p className="muted">Log in with the admin account of this polling booth.</p>
      <form autoComplete="off" onSubmit={submit}>
        <label>
          Username{" "}
          <input
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            required
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            autoFocus
          />
        </label>
        <label>
          Password{" "}
          <input
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required
            autoComplete="off"
          />
        </label>
        <SubmitButton busy={busy} className="primary">
          Log in
        </SubmitButton>
      </form>
      <Banner value={result} />
    </section>
  );
}

/** Warns staff when wrong voting codes are being typed (the station locks voting for a minute after 5). */
function LockoutBanner({ client, viewKey }: { client: AdminClient; viewKey: string }) {
  const [state, setState] = useState<BannerState | null>(null);
  usePolling(
    async () => {
      const status = await client.check();
      if (status.lockout_secs) {
        setState({
          kind: "bad",
          text: `Too many wrong voting codes were typed. Voting is paused for ${status.lockout_secs} seconds.`,
        });
      } else if (status.recent_wrong_codes) {
        const n = status.recent_wrong_codes;
        setState({ kind: "warn", text: `${n} wrong voting code${n === 1 ? " was" : "s were"} typed in the last minute.` });
      } else {
        setState(null);
      }
    },
    3000,
    [client, viewKey],
  );
  if (!state) return null;
  return (
    <div id="lockout" className={`banner ${state.kind}`} role="alert">
      {state.text}
    </div>
  );
}

function ElectionList({ onNew, onOpen }: { onNew: () => void; onOpen: (id: string) => void }) {
  const [elections, setElections] = useState<Election[] | null>(null);
  usePolling(async () => setElections((await listElections()).elections), 3000);

  return (
    <section id="view-list" className="view enter">
      <div className="card">
        <div className="row spread">
          <div>
            <h2>All elections</h2>
            <p className="muted">Create an election, then start voting by hand or let its schedule do it.</p>
          </div>
          <button type="button" className="primary" onClick={onNew}>
            New election
          </button>
        </div>
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Election</th>
                <th>Status</th>
                <th>Schedule</th>
                <th>Voters</th>
                <th>Voted</th>
                <th>
                  <span className="hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {elections?.map((e) => (
                <tr key={e.id}>
                  <td>
                    <strong>{e.title}</strong>
                    <div className="muted">{e.candidates.join(" · ")}</div>
                  </td>
                  <td>
                    <StatusBadge label={e.label} />
                  </td>
                  <td className="muted">{scheduleText(e)}</td>
                  <td>{e.voters}</td>
                  <td>{e.votes}</td>
                  <td>
                    <button type="button" className="small" onClick={() => onOpen(e.id)}>
                      Manage
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        {elections?.length === 0 && <p className="muted">No elections yet. Create the first one.</p>}
      </div>
    </section>
  );
}

function NewElection({
  client,
  onCancel,
  onCreated,
}: {
  client: AdminClient;
  onCancel: () => void;
  onCreated: (e: Election) => void;
}) {
  const [title, setTitle] = useState("");
  const [candidates, setCandidates] = useState("");
  const [voters, setVoters] = useState("");
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [result, setResult] = useState<BannerState | null>(null);
  const [busy, run] = useBusy();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => {
      const created = await attempt(
        () =>
          client.create({
            title,
            candidates: candidates.split("\n"),
            voter_csv: voters,
            starts_at: fromInput(start),
            ends_at: fromInput(end),
          }),
        setResult,
      );
      if (created) onCreated(created);
    });
  };

  return (
    <section className="view enter">
      <div className="card">
        <h2>New election</h2>
        <p className="muted">
          The name and candidates are locked once created. The voter list and times can be changed until voting starts.
        </p>
        <form autoComplete="off" onSubmit={submit}>
          <label>
            Election name{" "}
            <input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              required
              maxLength={120}
              autoFocus
            />
          </label>
          <label>
            Candidates <span className="hint">— one per line, at least 2</span>
            <textarea
              rows={4}
              value={candidates}
              onChange={(e) => setCandidates(e.target.value)}
              required
            />
          </label>
          <CsvField
            value={voters}
            onChange={setVoters}
            fileLabel={
              <>
                Voter list <span className="hint">— a CSV file with the header voter_id,voter_name</span>
              </>
            }
            rows={6}
            placeholder="voter_id,voter_name"
          />
          <div className="grid-2">
            <label>
              Start voting at <span className="hint">— optional</span>
              <input type="datetime-local" value={start} onChange={(e) => setStart(e.target.value)} />
            </label>
            <label>
              End voting at <span className="hint">— optional</span>
              <input type="datetime-local" value={end} onChange={(e) => setEnd(e.target.value)} />
            </label>
          </div>
          <div className="row">
            <SubmitButton busy={busy} className="primary">
              Create election
            </SubmitButton>
            <button type="button" onClick={onCancel}>
              Cancel
            </button>
          </div>
        </form>
        <Banner value={result} />
      </div>
    </section>
  );
}
