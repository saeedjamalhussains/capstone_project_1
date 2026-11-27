// Typed client for the TSBTChain JSON API served by the Rust (Axum) backend.

export type ElectionStatus = "draft" | "open" | "ended";
export type ElectionLabel = "draft" | "scheduled" | "open" | "ending" | "ended";
export type NodeState = "honest" | "crashed" | "byzantine";

export interface Election {
  id: string;
  title: string;
  candidates: string[];
  status: ElectionStatus;
  declared: boolean;
  label: ElectionLabel;
  created_at: number;
  starts_at: number | null;
  ends_at: number | null;
  voters: number;
  votes: number;
}

export type VerifyResponse =
  | { verified: "no" }
  | { verified: "yes"; token: string; expires_in: number };

export interface VoteResponse {
  receipt: string;
  status: "pending";
}

export interface ChainBlock {
  height: number;
  hash: string;
  prev_hash: string;
  timestamp: number;
  ballots: number;
  signers: number[];
}

export interface ChainView {
  election: Election;
  chain_id: string;
  height: number;
  blocks: ChainBlock[];
  pending: number;
}

export interface Audit {
  chain_valid: boolean;
  ballots_well_formed: boolean;
  ballots_on_chain: number;
  pending: number;
  voters_marked_voted: number;
  counts_consistent: boolean;
  audit_millis: number;
}

export type Results =
  | { title: string; outcome: "no_votes" }
  | { title: string; outcome: "tie"; tied: string[] }
  | { title: string; outcome: "winner"; winner: string; margin: number };

export type Receipt =
  | { status: "on_chain"; height: number; election_id: string; election: string }
  | { status: "pending"; election_id: string; election: string }
  | { status: "not_found" };

export interface AdminCheck {
  admin: true;
  lockout_secs: number | null;
  recent_wrong_codes: number;
}

export interface ValidatorNode {
  id: number;
  state: NodeState;
  height: number;
}

export interface Validators {
  nodes: ValidatorNode[];
  quorum: number;
  faults_tolerated: number;
  last_round: string[];
  last_round_micros: number | null;
  active_tokens: number;
  startup_millis: number;
}

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

export interface AdminLogin {
  username: string;
  password: string;
}

interface Options {
  admin?: AdminLogin;
  body?: unknown;
}

export async function api<T>(path: string, options: Options = {}): Promise<T> {
  const headers: Record<string, string> = { "content-type": "application/json" };
  if (options.admin) {
    headers["x-admin-user"] = options.admin.username;
    headers["x-admin-password"] = options.admin.password;
  }
  const response = await fetch(path, {
    method: options.body !== undefined ? "POST" : "GET",
    headers,
    body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
  });
  let data: unknown = {};
  try {
    data = await response.json();
  } catch {
    // empty body
  }
  if (!response.ok) {
    const raw =
      (data as { error?: string }).error ??
      `Something went wrong (error ${response.status}). Please try again.`;
    const message = raw.charAt(0).toUpperCase() + raw.slice(1) + (/[.!?]$/.test(raw) ? "" : ".");
    throw new ApiError(message, response.status);
  }
  return data as T;
}

export const errorMessage = (err: unknown): string =>
  err instanceof Error ? err.message : String(err);

export const listElections = () => api<{ elections: Election[] }>("/api/elections");
export const electionPath = (id: string, action: string) =>
  `/api/elections/${encodeURIComponent(id)}/${action}`;

/** Admin calls carry the login, which lives only in React state (never in storage). */
export function adminClient(admin: AdminLogin) {
  const path = (id: string, action: string) =>
    `/api/admin/elections/${encodeURIComponent(id)}/${action}`;
  return {
    check: () => api<AdminCheck>("/api/admin/check", { admin }),
    create: (body: {
      title: string;
      candidates: string[];
      voter_csv: string;
      starts_at: number | null;
      ends_at: number | null;
    }) => api<Election>("/api/admin/elections", { admin, body }),
    action: <T = unknown>(id: string, action: string, body: unknown = {}) =>
      api<T>(path(id, action), { admin, body }),
    validators: (id: string) => api<Validators>(path(id, "validators"), { admin }),
    /** Downloads one election as a CSV file: its summary, or its voter list. */
    download: async (id: string, kind: "summary" | "voters") => {
      const response = await fetch(path(id, `export/${kind}`), {
        headers: { "x-admin-user": admin.username, "x-admin-password": admin.password },
      });
      if (!response.ok) {
        const data = (await response.json().catch(() => ({}))) as { error?: string };
        throw new ApiError(data.error ?? `Download failed (error ${response.status}).`, response.status);
      }
      const name = /filename="([^"]+)"/.exec(response.headers.get("content-disposition") ?? "")?.[1];
      const url = URL.createObjectURL(await response.blob());
      const link = document.createElement("a");
      link.href = url;
      link.download = name ?? `${kind}.csv`;
      link.click();
      URL.revokeObjectURL(url);
    },
  };
}

export type AdminClient = ReturnType<typeof adminClient>;
