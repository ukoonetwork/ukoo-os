use super::*;

fn report() -> Report {
    let part = |heading: &str, points: &[(&str, usize)]| ReportSection {
        heading: heading.into(),
        lead: String::new(),
        points: points.iter().map(|(text, source)| ReportPoint { text: (*text).into(), source: *source }).collect(),
    };
    let source = |name: &str| ReportSource { title: name.into(), site: "example.org".into(), link: format!("https://example.org/{name}") };
    Report {
        title: "MPC wallets".into(),
        sections: vec![
            part("How signing works", &[("Each party holds one share of the key.", 1), ("Signing takes three rounds.", 2)]),
            part("Safe compared", &[("A Safe is a contract on each chain.", 2)]),
        ],
        sources: vec![source("shares"), source("rounds")],
        looked_up: "MPC wallets".into(),
        read: 2,
    }
}

fn page(name: &str, text: &str) -> Read {
    Read { title: name.into(), site: "example.org".into(), link: format!("https://example.org/{name}"), text: text.into() }
}

#[test]
fn changes_asked_for_are_caught() {
    let on = |what: &str| Some(Edit::On(what.into()));
    for (said, wanted) in [
        ("Please add that to the doc.", Some(Edit::That)),
        ("Can you put this in the report?", Some(Edit::That)),
        ("Add what you just said to my document.", Some(Edit::That)),
        ("Put your answer into the report.", Some(Edit::That)),
        ("Add a section on recovery.", on("recovery")),
        ("Fren, add a section on recovery to the doc.", on("recovery")),
        ("Add more about key refresh to the report.", on("key refresh")),
        ("Add EIP-7702 to the report.", on("EIP-7702")),
        ("Expand the part on signing.", on("signing")),
        ("Can you go deeper on the legal side in the doc?", on("legal side")),
        ("Take out the part about Safe.", Some(Edit::Remove("Safe".into()))),
        ("Remove the Safe section from the report.", Some(Edit::Remove("Safe".into()))),
        ("Undo that.", Some(Edit::Undo)),
        ("Put it back the way it was.", Some(Edit::Undo)),
        ("Close the doc.", Some(Edit::Close)),
        ("Okay, we're done with the report.", Some(Edit::Close)),
    ] {
        assert_eq!(asked(said), wanted, "{said}");
    }
}

#[test]
fn other_talk_is_no_change() {
    for said in [
        "Add salt to the soup.",
        "I'll add that to my notes later.",
        "Did you add that to the report?",
        "Put the phone in the drawer.",
        "Put it back in the fridge.",
        "I can't undo what happened.",
        "Close the door.",
        "Write me a report on solar power.",
        "Add that.",
        "Remove that part.",
        "Can you expand on that idea?",
    ] {
        assert_eq!(asked(said), None, "{said}");
    }
}

#[test]
fn that_is_the_last_question_and_its_answer() {
    let lines = [
        (true, "What's MPC?".to_string()),
        (false, "Splitting a key.".to_string()),
        (true, "How does recovery work?".to_string()),
        (false, "Two recovery keys open the backup.".to_string()),
        (true, "Add that to the doc.".to_string()),
    ];
    let wanted = Some(("How does recovery work?".to_string(), "Two recovery keys open the backup.".to_string()));
    assert_eq!(that(&lines, "Add that to the doc."), wanted, "the ask itself is left out");
    assert_eq!(that(&lines[..4], "Add that to the doc."), wanted, "before it's kept");
    assert_eq!(that(&lines[..1], "Add that."), None, "nothing answered yet");
}

#[test]
fn a_part_is_found_by_its_heading() {
    assert_eq!(part_on(&report(), "signing"), Some(0));
    assert_eq!(part_on(&report(), "the Safe"), Some(1));
    assert_eq!(part_on(&report(), "recovery"), None);
}

#[test]
fn a_new_part_is_held_to_its_pages_and_numbered_after_the_others() {
    let read = [
        page("recovery", &"Two of three recovery keys open the backup of each share. ".repeat(8)),
        page("rounds", &"Signing takes three rounds between the parties. ".repeat(8)),
    ];
    let written = r#"{"heading": "Recovery", "lead": "Recovery keys open the backups.", "points": [
        {"text": "Two of three recovery keys open the backup of each share.", "source": 1},
        {"text": "Signing takes three rounds.", "source": 2},
        {"text": "Recovery takes 12 hours.", "source": 1}]}"#;
    let (next, heading) = with_part(&report(), written, &read, "MPC wallets recovery", None).unwrap();
    assert_eq!(heading, "Recovery");
    let added = next.sections.last().unwrap();
    assert_eq!(added.points.len(), 1, "a repeat and a number no page holds are dropped: {:?}", added.points);
    assert_eq!(added.points[0].source, 3, "the new page comes after the two the report names");
    assert_eq!(next.sources.len(), 3);
    assert_eq!(next.read, 4);
    assert_eq!(next.looked_up, "MPC wallets; MPC wallets recovery");
    assert!(next.sections[..2] == report().sections[..], "the other parts stay as they were");
}

#[test]
fn adding_to_a_part_keeps_its_heading() {
    let read = [page("tss", &"Threshold signing splits the nonce between both parties in every session. ".repeat(6))];
    let written = r#"{"heading": "Nonces", "lead": "", "points": [
        {"text": "Threshold signing splits the nonce between both parties in every session.", "source": 1}]}"#;
    let (next, heading) = with_part(&report(), written, &read, "signing", Some(0)).unwrap();
    assert_eq!(heading, "How signing works");
    assert_eq!(next.sections.len(), 2);
    assert_eq!(next.sections[0].points.len(), 3);
}

#[test]
fn taking_a_part_out_drops_the_sources_only_it_named() {
    let next = without(&report(), 0).unwrap();
    assert_eq!(next.sections.len(), 1);
    assert_eq!(next.sources.len(), 1, "only the page the Safe part names stays");
    assert_eq!(next.sections[0].points[0].source, 1);
    assert_eq!(without(&next, 0), None, "the only part stays");
}

#[test]
fn a_part_not_there_is_answered_with_the_parts_there_are() {
    let headings = ["Signing".to_string(), "Recovery".to_string(), "Costs".to_string()];
    assert_eq!(no_part("Safe", &headings), "The report has no part on Safe. Its parts are \"Signing\", \"Recovery\" and \"Costs\".");
    assert_eq!(no_part("Safe", &headings[..1]), "The report has no part on Safe. Its parts are \"Signing\".");
}

#[test]
fn the_adding_call_reads_what_they_asked_and_not_as_fact_what_they_were_told() {
    let asked = ("How does recovery work?".to_string(), "No server is needed.".to_string());
    let prompt = to_add(&report(), "", Some(&asked), None, &[page("a", "Words.")]);
    assert!(prompt.contains("\"How signing works\", \"Safe compared\""), "{prompt}");
    assert!(prompt.contains("not what they were told"), "{prompt}");
    let into = to_add(&report(), "signing", None, Some(0), &[page("a", "Words.")]);
    assert!(into.contains("Add to its part \"How signing works\""), "{into}");
}

#[test]
fn a_change_asked_for_isnt_looked_up() {
    for said in
        ["Please add that to the doc.", "Add a section on recovery.", "Expand the part on signing.", "Take out the part about Safe."]
    {
        assert!(crate::lookup::outright(said).is_none() && !crate::lookup::asks_to_look(said), "{said}");
    }
}
