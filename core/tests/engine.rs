//! Whole-election scenarios against the engine, without any transport. HTTP concerns (admin
//! login, JSON errors, security headers) are tested in the Go gateway.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tsbtchain::engine::{
    Config, CoreResult, Kind, NewElection, Outcome, ReceiptStatus, ResultView, Station, Verification, now,
};

const VOTERS_A: &str = "voter_id,voter_name\nAB1001,Asha Rao\nAB1002,Imran Khan\nAB1003,Meena Iyer\nAB1004,John Smith\n";
const VOTERS_B: &str = "voter_id,voter_name\nAB1001,Asha Rao\nCB2001,Priya Nair\n";

fn config() -> Config {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tsbtchain-engine-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    Config { socket: dir.join("core.sock"), data_dir: dir, token_ttl_secs: 120, seal_interval_secs: 10 }
}

fn kind<T: std::fmt::Debug>(r: CoreResult<T>) -> Kind {
    r.expect_err("expected an error").kind
}

struct H {
    s: Arc<Station>,
}

impl H {
    fn new(config: &Config) -> Self {
        Self { s: Station::open(config).unwrap() }
    }

    fn new_election(title: &str, voters: &str, starts_at: Option<u64>, ends_at: Option<u64>) -> NewElection {
        NewElection {
            title: title.into(),
            candidates: vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
            voter_csv: voters.into(),
            starts_at,
            ends_at,
        }
    }

    fn create(&self, title: &str, voters: &str) -> String {
        let e = self.s.create(Self::new_election(title, voters, None, None), now()).unwrap();
        assert_eq!(e.status, "draft");
        e.id
    }

    fn start(&self, id: &str) -> CoreResult<()> {
        self.s.admin(id, |e, _| e.start()).map(|_| ())
    }

    fn end(&self, id: &str) -> CoreResult<()> {
        self.s.admin(id, |e, _| e.end()).map(|_| ())
    }

    fn verify(&self, id: &str, voter: &str, name: &str) -> CoreResult<Verification> {
        self.s.with(id, |e| e.verify(voter, name, now()))
    }

    fn token(&self, id: &str, voter: &str, name: &str) -> String {
        match self.verify(id, voter, name).unwrap() {
            Verification::Yes { token, .. } => token,
            Verification::No => panic!("{voter} not verified"),
        }
    }

    fn cast(&self, id: &str, voter: &str, name: &str, choice: usize) -> String {
        let token = self.token(id, voter, name);
        self.s.vote(id, &token, choice, now()).unwrap()
    }

    fn seal(&self, id: &str) -> Option<u64> {
        self.s.with(id, |e| e.seal()).unwrap()
    }

    fn declare(&self, id: &str) -> ResultView {
        let e = self.s.admin(id, |e, _| e.declare()).unwrap();
        assert!(e.declared);
        self.s.with(id, |e| e.results()).unwrap()
    }

    fn status_of(&self, id: &str) -> &'static str {
        self.s.list(now()).unwrap().into_iter().find(|e| e.id == id).unwrap().status
    }

    fn set_node(&self, id: &str, node: usize, state: &str) {
        self.s.with(id, |e| e.set_validator(node, state, now())).unwrap();
    }
}

fn other_token(token: &str) -> &'static str {
    if token == "1000000" { "1000001" } else { "1000000" }
}

#[test]
fn bad_input_is_refused_and_drafts_do_not_accept_voters() {
    let h = H::new(&config());
    let bad_csv = NewElection { voter_csv: "voter_id,voter_name\nAB1,Asha\nAB 2,Ravi\n".into(), ..H::new_election("T", VOTERS_A, None, None) };
    let err = h.s.create(bad_csv, now()).unwrap_err();
    assert_eq!(err.kind, Kind::BadRequest);
    assert!(err.message.contains("line 3"), "{err}");

    let one_candidate = NewElection { candidates: vec!["A".into(), " ".into()], ..H::new_election("T", VOTERS_A, None, None) };
    assert_eq!(kind(h.s.create(one_candidate, now())), Kind::BadRequest);
    assert_eq!(kind(h.s.create(H::new_election("T", VOTERS_A, None, Some(1000)), now())), Kind::BadRequest);

    let id = h.create("Student Council", VOTERS_A);
    let listed = &h.s.list(now()).unwrap()[0];
    assert_eq!((listed.id.as_str(), listed.voters), (id.as_str(), 4));

    let err = h.verify(&id, "AB1001", "Asha Rao").unwrap_err();
    assert_eq!(err.kind, Kind::Conflict);
    assert!(err.message.contains("not started"));
}

#[test]
fn full_election_flow_and_restart() {
    let config = config();
    let h = H::new(&config);
    let id = h.create("Student Council", VOTERS_A);
    h.start(&id).unwrap();
    assert_eq!(kind(h.start(&id)), Kind::Conflict);

    assert_eq!(h.verify(&id, "AB1001", "Asha Reddy").unwrap(), Verification::No);
    let token = h.token(&id, "ab1001", " ASHA rao ");
    assert_eq!(kind(h.s.vote(&id, other_token(&token), 0, now())), Kind::BadRequest);
    let receipt = h.s.vote(&id, &token, 0, now()).unwrap();
    assert_eq!(kind(h.s.vote(&id, &token, 1, now())), Kind::BadRequest);
    assert_eq!(kind(h.verify(&id, "AB1001", "Asha Rao")), Kind::Conflict);

    let found = h.s.receipt(&receipt).unwrap().unwrap();
    assert_eq!((found.status, found.election.as_str()), (ReceiptStatus::Pending, "Student Council"));
    assert_eq!(h.seal(&id), Some(1));
    assert_eq!(h.s.receipt(&receipt).unwrap().unwrap().status, ReceiptStatus::OnChain { height: 1 });

    h.cast(&id, "AB1002", "Imran Khan", 1);
    h.cast(&id, "AB1003", "Meena Iyer", 1);
    let audit = h.s.with(&id, |e| e.audit()).unwrap();
    assert!(audit.chain_valid && audit.counts_consistent);

    assert_eq!(kind(h.s.with(&id, |e| e.results())), Kind::Forbidden);
    assert_eq!(kind(h.s.delete(&id)), Kind::Conflict);
    assert_eq!(kind(h.s.admin(&id, |e, _| e.declare())), Kind::Conflict);
    h.end(&id).unwrap();
    let err = h.s.with(&id, |e| e.results()).unwrap_err();
    assert!(err.kind == Kind::Forbidden && err.message.contains("not been declared"));
    let declared = h.declare(&id);
    assert_eq!(declared.outcome, Outcome::Winner { name: "Beta".into(), margin: 1 });
    assert_eq!(kind(h.s.admin(&id, |e, _| e.declare())), Kind::Conflict);
    assert_eq!(kind(h.verify(&id, "AB1004", "John Smith")), Kind::Conflict);
    assert_eq!(kind(h.s.delete(&id)), Kind::Conflict);

    // Restarting reloads and re-checks every election; results are unchanged.
    drop(h);
    let reopened = H::new(&config);
    assert_eq!(reopened.s.with(&id, |e| e.results()).unwrap(), declared);
    assert_eq!(reopened.status_of(&id), "ended");
}

#[test]
fn two_open_elections_are_independent() {
    let h = H::new(&config());
    let a = h.create("Election A", VOTERS_A);
    let b = h.create("Election B", VOTERS_B);
    h.start(&a).unwrap();
    h.start(&b).unwrap();
    assert_eq!(h.verify(&b, "AB1002", "Imran Khan").unwrap(), Verification::No);
    h.cast(&a, "AB1001", "Asha Rao", 0);
    h.cast(&b, "AB1001", "Asha Rao", 2);
    assert_eq!(kind(h.verify(&a, "AB1001", "Asha Rao")), Kind::Conflict);
    assert_eq!(kind(h.verify(&b, "AB1001", "Asha Rao")), Kind::Conflict);
    h.cast(&b, "CB2001", "Priya Nair", 2);
    h.end(&a).unwrap();
    h.end(&b).unwrap();
    assert_eq!(h.declare(&a).outcome, Outcome::Winner { name: "Alpha".into(), margin: 1 });
    assert_eq!(h.declare(&b).outcome, Outcome::Winner { name: "Gamma".into(), margin: 2 });
}

#[test]
fn schedule_opens_and_ends_voting() {
    let h = H::new(&config());
    let (start, end) = (now() + 100, now() + 200);
    let id = h.s.create(H::new_election("Scheduled", VOTERS_A, Some(start), Some(end)), now()).unwrap().id;
    assert_eq!(h.s.list(now()).unwrap()[0].label, "scheduled");
    h.s.tick(start - 1);
    assert_eq!(h.status_of(&id), "draft");
    h.s.tick(start);
    assert_eq!(h.status_of(&id), "open");
    h.cast(&id, "AB1001", "Asha Rao", 1);
    h.s.tick(end);
    assert_eq!(h.status_of(&id), "ended");
    assert_eq!(h.declare(&id).outcome, Outcome::Winner { name: "Beta".into(), margin: 1 });
}

#[test]
fn schedule_and_voter_list_rules() {
    let h = H::new(&config());
    let id = h.create("Rules", VOTERS_A);
    let schedule = |s: Option<u64>, e: Option<u64>| h.s.admin(&id, |el, now| el.set_schedule(s, e, now));
    assert_eq!(kind(schedule(Some(now() + 50), Some(now() + 10))), Kind::BadRequest);
    assert!(schedule(None, Some(now() + 500)).unwrap().ends_at.is_some());
    let voters = |csv: &str| {
        let roll = tsbtchain::engine::parse_voters(csv)?;
        h.s.admin(&id, |e, _| e.set_voters(roll, csv))
    };
    assert_eq!(voters(VOTERS_B).unwrap().voters, 2);
    h.start(&id).unwrap();
    assert_eq!(kind(voters(VOTERS_A)), Kind::Conflict);
    assert_eq!(kind(schedule(Some(now() + 5), Some(now() + 500))), Kind::Conflict);
    assert!(schedule(None, Some(now() + 900)).is_ok());
}

#[test]
fn only_drafts_can_be_deleted_and_ids_are_checked() {
    let config = config();
    let h = H::new(&config);
    let id = h.create("Draft", VOTERS_A);
    h.s.delete(&id).unwrap();
    assert!(!config.data_dir.join("elections").join(&id).exists());
    assert_eq!(kind(h.s.delete(&id)), Kind::NotFound);
    for bad in ["../../etc", "0123456789abcdeg", "ABCDEF0123456789", "0000000000000000"] {
        assert_eq!(kind(h.s.with(bad, |e| e.chain_view(now()))), Kind::NotFound, "{bad}");
    }
}

#[test]
fn validator_faults_are_per_election() {
    let h = H::new(&config());
    let a = h.create("A", VOTERS_A);
    let b = h.create("B", VOTERS_A);
    h.start(&a).unwrap();
    h.start(&b).unwrap();
    h.set_node(&a, 0, "crashed");
    h.set_node(&a, 3, "crashed");
    assert_eq!(kind(h.s.with(&a, |e| e.set_validator(4, "crashed", now()))), Kind::NotFound);
    assert_eq!(kind(h.s.with(&a, |e| e.set_validator(1, "asleep", now()))), Kind::BadRequest);
    h.cast(&a, "AB1001", "Asha Rao", 0);
    h.cast(&b, "AB1001", "Asha Rao", 0);
    assert_eq!(h.seal(&a), None);
    assert_eq!(h.seal(&b), Some(1));
    assert_eq!(kind(h.end(&a)), Kind::Conflict);
    h.set_node(&a, 3, "honest");
    h.end(&a).unwrap();
}

#[test]
fn wrong_codes_lock_the_whole_station() {
    let h = H::new(&config());
    let a = h.create("A", VOTERS_A);
    let b = h.create("B", VOTERS_A);
    h.start(&a).unwrap();
    h.start(&b).unwrap();
    for i in 0..5 {
        let id = if i % 2 == 0 { &a } else { &b };
        assert_eq!(kind(h.s.vote(id, "1234567", 0, now())), Kind::BadRequest);
    }
    let err = h.s.vote(&a, "1234567", 0, now()).unwrap_err();
    assert!(err.kind == Kind::TooManyRequests && err.message.contains("locked"));
    assert_eq!(kind(h.s.vote(&b, "12ab", 0, now())), Kind::TooManyRequests);
    assert!(h.s.admin_status(now()).lockout_secs.unwrap() > 0);
}

#[test]
fn tampered_election_is_refused_at_startup() {
    let config = config();
    let h = H::new(&config);
    let id = h.create("A", VOTERS_A);
    h.start(&id).unwrap();
    h.cast(&id, "AB1001", "Asha Rao", 0);
    h.seal(&id);
    drop(h);
    let db = config.data_dir.join("elections").join(&id).join("tsbtchain.db");
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut data: Vec<u8> = conn.query_row("SELECT data FROM blocks WHERE height = 1", [], |r| r.get(0)).unwrap();
    let last = data.len() - 1;
    data[last] ^= 1;
    conn.execute("UPDATE blocks SET data = ?1 WHERE height = 1", [&data]).unwrap();
    drop(conn);
    let err = Station::open(&config).err().unwrap();
    assert!(err.contains(&id) && err.contains("failed validation"), "{err}");
}

#[test]
fn voter_list_keeps_names_for_the_admin_export() {
    let config = config();
    let h = H::new(&config);
    let id = h.create("A", VOTERS_A);
    drop(h);
    let bytes = std::fs::read(config.data_dir.join("elections").join(&id).join("tsbtchain.db")).unwrap();
    let text = String::from_utf8_lossy(&bytes).to_lowercase();
    assert!(text.contains("ab1001"));
    // The admin export needs the names, so the uploaded list is kept in the private election file.
    assert!(text.contains("asha") && text.contains("meena") && text.contains("john smith"));
}

#[test]
fn declared_result_handles_ties_and_no_votes() {
    let h = H::new(&config());
    let tie = h.create("Tie", VOTERS_A);
    let empty = h.create("Empty", VOTERS_A);
    for id in [&tie, &empty] {
        h.start(id).unwrap();
    }
    h.cast(&tie, "AB1001", "Asha Rao", 0);
    h.cast(&tie, "AB1002", "Imran Khan", 2);
    for id in [&tie, &empty] {
        h.end(id).unwrap();
    }
    assert_eq!(h.declare(&tie).outcome, Outcome::Tie(vec!["Alpha".into(), "Gamma".into()]));
    assert_eq!(h.declare(&empty).outcome, Outcome::NoVotes);
}

#[test]
fn voter_export_lists_names_and_who_voted() {
    let h = H::new(&config());
    let id = h.create("Export", VOTERS_A);
    h.start(&id).unwrap();
    h.cast(&id, "AB1002", "Imran Khan", 0);
    let rows = h.s.with(&id, |e| e.export_voters()).unwrap();
    assert_eq!(rows.len(), 4);
    let row = |v: &str| rows.iter().find(|r| r.voter_id.eq_ignore_ascii_case(v)).unwrap();
    assert_eq!(row("AB1002").voter_name, "Imran Khan");
    assert!(row("AB1002").voted);
    assert!(!row("AB1001").voted);
}
