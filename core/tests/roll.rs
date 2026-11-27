use tsbtchain::roll::{RollError, Verdict, VoterRoll};

const ROLL: &str = "\
voter_id,voter_name
AB1001,Asha Rao
AB1002,\"Khan, Imran\"
ab-1003,John Smith
";

fn roll() -> VoterRoll {
    VoterRoll::from_csv(ROLL.as_bytes()).unwrap()
}

fn load_err(csv: &str) -> RollError {
    VoterRoll::from_csv(csv.as_bytes()).unwrap_err()
}

#[test]
fn verifies_matching_id_and_name() {
    let roll = roll();
    assert_eq!(roll.len(), 3);
    assert_eq!(roll.verify("AB1001", "Asha Rao"), Verdict::Yes);
    assert_eq!(roll.verify("AB1001", "Asha Rao").to_string(), "yes");
}

#[test]
fn rejects_wrong_name_and_unknown_id() {
    let roll = roll();
    assert_eq!(roll.verify("AB1001", "Asha Reddy"), Verdict::No);
    assert_eq!(roll.verify("AB9999", "Asha Rao"), Verdict::No);
    assert_eq!(roll.verify("AB1002", "Asha Rao"), Verdict::No);
    assert_eq!(roll.verify("AB9999", "Asha Rao").to_string(), "no");
}

#[test]
fn ignores_case_and_spacing() {
    let roll = roll();
    assert_eq!(roll.verify(" ab1001 ", "  ASHA   rao "), Verdict::Yes);
    assert_eq!(roll.verify("AB-1003", "john smith"), Verdict::Yes);
}

#[test]
fn handles_quoted_names_with_commas() {
    assert_eq!(roll().verify("AB1002", "Khan, Imran"), Verdict::Yes);
}

#[test]
fn rejects_malformed_input() {
    let roll = roll();
    assert_eq!(roll.verify("", "Asha Rao"), Verdict::No);
    assert_eq!(roll.verify("AB1001", ""), Verdict::No);
    assert_eq!(roll.verify("AB 1001", "Asha Rao"), Verdict::No);
    assert_eq!(roll.verify("AB1001", "Asha\nRao"), Verdict::No);
    assert_eq!(roll.verify(&"A".repeat(65), "Asha Rao"), Verdict::No);
}

#[test]
fn reports_bad_rows_by_line() {
    assert_eq!(
        load_err("voter_id,voter_name\nAB1,Asha\nab1,Other\n"),
        RollError::DuplicateVoterId { line: 3 }
    );
    assert_eq!(
        load_err("voter_id,voter_name\nAB1,Asha\nAB 2,Ravi\n"),
        RollError::InvalidVoterId { line: 3 }
    );
    assert_eq!(
        load_err("voter_id,voter_name\nAB1,   \n"),
        RollError::InvalidName { line: 2 }
    );
    assert_eq!(
        load_err("voter_id,voter_name\nAB1,Asha,extra\n"),
        RollError::Csv { line: 2 }
    );
}

#[test]
fn rejects_bad_header_and_empty_roll() {
    assert_eq!(load_err("id,name\nAB1,Asha\n"), RollError::InvalidHeader);
    assert_eq!(
        load_err("voter_id,voter_name,vote\nAB1,Asha,yes\n"),
        RollError::InvalidHeader
    );
    assert_eq!(load_err(""), RollError::Empty);
    assert_eq!(load_err("voter_id,voter_name\n"), RollError::Empty);
}

#[test]
fn matches_composed_and_decomposed_accents() {
    let roll =
        VoterRoll::from_csv("voter_id,voter_name\nAB1,Jos\u{e9} Kumar\n".as_bytes()).unwrap();
    assert_eq!(roll.verify("AB1", "Jose\u{301} Kumar"), Verdict::Yes);
    assert_eq!(roll.verify("AB1", "Jose Kumar"), Verdict::No);
}

#[test]
fn saves_and_restores_without_names() {
    let roll = roll();
    let bytes = roll.to_bytes();
    let text = String::from_utf8_lossy(&bytes).to_lowercase();
    assert!(!text.contains("asha") && !text.contains("khan") && !text.contains("smith"));

    let restored = VoterRoll::from_bytes(&bytes).unwrap();
    assert_eq!(restored.len(), 3);
    assert_eq!(restored.verify("AB1001", "Asha Rao"), Verdict::Yes);
    assert_eq!(restored.verify("AB1001", "Someone Else"), Verdict::No);
    assert_eq!(VoterRoll::from_bytes(&[]).unwrap_err(), RollError::Empty);
    assert!(VoterRoll::from_bytes(&bytes[..bytes.len() - 1]).is_err());
}
