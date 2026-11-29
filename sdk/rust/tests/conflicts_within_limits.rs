//! The helpers that keep any add-on's conflicts within the core's limits: `shown` for a name in a
//! sentence, and `capped` for the whole list.

use hd_addon_sdk::Conflict;
use hd_addon_sdk::conflicts::{MAX_CONFLICTS, capped, shown};

#[test]
fn shown_turns_control_characters_into_spaces_and_cuts_with_an_ellipsis() {
    assert_eq!(shown("nas-01", 10), "nas-01");
    assert_eq!(shown("nas\n01\t", 10), "nas 01 ");
    assert_eq!(shown("abcdefghij", 10), "abcdefghij");
    assert_eq!(shown("abcdefghijk", 10), "abcdefghi…");
    // Characters, not bytes.
    assert_eq!(shown("èèèèè", 4), "èèè…");
}

fn things(n: usize) -> Vec<usize> {
    (0..n).collect()
}

fn conflict(i: &usize) -> Conflict {
    let thing = format!("thing-{i:04}");
    Conflict::new([
        ("en", format!("{thing} is not imported.")),
        ("it", format!("{thing} non è importato.")),
    ])
}

fn more(more: usize, listed: usize) -> Conflict {
    Conflict::new([
        (
            "en",
            format!("{more} more; the list shows the first {listed}."),
        ),
        (
            "it",
            format!("Altri {more}; l'elenco mostra i primi {listed}."),
        ),
    ])
}

#[test]
fn a_list_within_the_limit_is_every_conflict_in_order() {
    let all = things(MAX_CONFLICTS);
    let list = capped(&all, conflict, more);
    assert_eq!(list.len(), MAX_CONFLICTS);
    assert_eq!(list[0].sentence["en"], "thing-0000 is not imported.");
    assert_eq!(list[999].sentence["it"], "thing-0999 non è importato.");
    assert!(capped(&things(0), conflict, more).is_empty());
}

#[test]
fn a_longer_list_ends_with_a_conflict_counting_the_things_left_out() {
    let all = things(1200);
    let list = capped(&all, conflict, more);
    assert_eq!(list.len(), MAX_CONFLICTS);
    assert_eq!(list[998].sentence["en"], "thing-0998 is not imported.");
    assert_eq!(
        list[999].sentence["en"],
        "201 more; the list shows the first 999."
    );
    assert_eq!(
        list[999].sentence["it"],
        "Altri 201; l'elenco mostra i primi 999."
    );
}
