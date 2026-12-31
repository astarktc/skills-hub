use super::*;

#[test]
fn a_reported_occupant_is_admitted_exactly_as_reported() {
    let base = PathBuf::from(format!("/occupants-test/{}", uuid::Uuid::new_v4()));
    let occupant = base.join("skills/alpha");
    assert!(!is_reported(&occupant));
    report(&occupant);
    assert!(is_reported(&occupant));
    // A trailing separator spells the same entry.
    assert!(is_reported(Path::new(&format!("{}/", occupant.display()))));
    // Nothing inside it, above it or beside it is reported.
    assert!(!is_reported(&occupant.join("SKILL.md")));
    assert!(!is_reported(&base.join("skills")));
    assert!(!is_reported(&base.join("skills/beta")));
    assert!(reported().contains(&occupant));
}

/// One distinct folder past the bound evicts the oldest, and only that one.
#[test]
fn the_first_folder_past_the_bound_evicts_the_oldest_alone() {
    let mut record = Record::new();
    let at = |index: usize| PathBuf::from(format!("/skills/{index}"));
    for index in 0..=CAPACITY {
        record.report(&at(index));
    }
    assert!(!record.holds(&at(0)));
    assert!((1..=CAPACITY).all(|index| record.holds(&at(index))));
}

/// A folder reported again is the most recent, and still one of the bound.
#[test]
fn a_folder_reported_again_is_the_most_recent() {
    let mut record = Record::new();
    let at = |index: usize| PathBuf::from(format!("/skills/{index}"));
    for index in 0..CAPACITY {
        record.report(&at(index));
    }
    record.report(&at(0));
    record.report(&at(CAPACITY));
    assert!(record.holds(&at(0)));
    assert!(!record.holds(&at(1)));
    assert_eq!(record.by_path.len(), CAPACITY);
    assert_eq!(record.by_order.len(), CAPACITY);
}

/// One bulk action over a large library — 200 skills, 10 projects, 5 harness
/// folders, a folder in every way — still admits every row of its ask.
#[test]
fn every_row_of_one_large_ask_stays_admitted() {
    let mut record = Record::new();
    let rows: Vec<PathBuf> = (0..200 * 10 * 5)
        .map(|index| PathBuf::from(format!("/ask/{index}")))
        .collect();
    for row in &rows {
        record.report(row);
    }
    assert!(rows.iter().all(|row| record.holds(row)));
}
