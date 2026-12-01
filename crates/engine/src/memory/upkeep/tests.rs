use super::*;

#[test]
fn a_rule_for_the_day_never_replaces_another() {
    assert_eq!(settle(Verdict::Updated, true, false), Settled::Beside, "the one for good is back the next day");
    assert_eq!(settle(Verdict::Updated, false, false), Settled::Beside, "both rules for the day stay");
    assert_eq!(settle(Verdict::Same, false, true), Settled::Replace, "said for good, it lasts");
    assert_eq!(settle(Verdict::Same, true, false), Settled::Skip);
    assert_eq!(settle(Verdict::Same, false, false), Settled::Skip);
    assert_eq!(settle(Verdict::Updated, true, true), Settled::Replace);
    assert_eq!(settle(Verdict::Updated, false, true), Settled::Replace);
    assert_eq!(settle(Verdict::Different, false, false), Settled::Beside);
}

#[test]
fn a_preference_for_today_ends_that_night() {
    let at =
        |day: i8, hour: i8| jiff::civil::date(2026, 11, day).at(hour, 0, 0, 0).to_zoned(TimeZone::UTC).unwrap().timestamp().as_second();
    assert_eq!(ends(Lasts::Today, at(11, 21), &TimeZone::UTC), Some(at(12, 4)));
    assert_eq!(ends(Lasts::Always, at(11, 21), &TimeZone::UTC), None);
}

fn turn(speaker: Speaker, text: &str, actions: Option<&str>) -> Turn {
    Turn { at: 0, speaker, text: text.into(), actions: actions.map(str::to_string), guest: false }
}

#[test]
fn evidence_must_be_what_a_person_said() {
    let person = vec![(10, plain("My brother Baraka — he's back on Sunday!")), (20, plain("I don't take sugar."))];
    assert_eq!(evidence_at("he's back on Sunday", &person), Some(10));
    assert_eq!(evidence_at("My BROTHER, Baraka", &person), Some(10));
    assert_eq!(evidence_at("I don\u{2019}t take sugar", &person), Some(20));
    assert_eq!(evidence_at("Baraka is back", &person), None);
    assert_eq!(evidence_at("sugar", &person), None);
    assert_eq!(evidence_at("ther Baraka", &person), None);
}

#[test]
fn a_line_of_its_cited_for_their_correction_counts_as_their_reply() {
    let turns = [
        Turn { at: 1, ..turn(Speaker::Person, "Any plans for this month?", None) },
        Turn { at: 2, ..turn(Speaker::Ukoo, "Zawadi turns five on 20 November. Party time?", None) },
        Turn { at: 3, ..turn(Speaker::Person, "No, it's the 21st.", None) },
        Turn { at: 4, ..turn(Speaker::Ukoo, "Sorry, the 21st it is.", None) },
    ];
    let person: Vec<(i64, String)> = turns.iter().filter(|t| t.speaker == Speaker::Person).map(|t| (t.at, plain(&t.text))).collect();
    let said_at = |text: &str, evidence: &str| said_at(text, evidence, &person, &turns, &TimeZone::UTC);
    let cited = "Zawadi turns five on 20 November.";
    assert_eq!(said_at("Zawadi's birthday is on the 21st.", cited), Some((3, "No, it's the 21st.".into())));
    assert_eq!(said_at("Zawadi turns five.", cited), None, "nothing of it put right");
    assert_eq!(said_at("Fren put it right: the 21st.", "Sorry, the 21st it is."), None, "no line of theirs after it");
    assert_eq!(said_at("They have plans.", "Any plans for this month?"), Some((1, "Any plans for this month?".into())));
}

#[test]
fn a_fact_of_only_what_they_asked_isnt_kept() {
    let lines = [
        "I'm cooking on Saturday. How long should I boil eggs for soft yolks?",
        "Any other tips?",
        "Can you remember that Imani starts school in January?",
        "Did I tell you Amina asked me to be her bridesmaid?",
    ]
    .map(String::from);
    assert!(only_asked("Person asked about boiling eggs for soft yolks.", "How long should I boil eggs for soft yolks", &lines));
    assert!(only_asked("The person asked for tips.", "Any other tips?", &lines));
    assert!(!only_asked("Person asked about cooking on Saturday.", "I'm cooking on Saturday", &lines), "from what they told");
    let remember = "Can you remember that Imani starts school in January";
    assert!(!only_asked("The person asked Fren to remember that Imani starts school in January.", remember, &lines), "telling it");
    let amina = "Amina asked me to be her bridesmaid";
    assert!(!only_asked("Amina asked the person to be her bridesmaid.", amina, &lines), "someone else asked");
}

#[test]
fn a_fact_that_only_quotes_its_evidence_isnt_kept() {
    assert!(only_quotes("The person said 'the bus is late again.'", "The bus is late again."));
    assert!(only_quotes("Amina mentioned \"the van is blue\".", "the van is blue"));
    assert!(only_quotes("Otieno asked what time is it", "What time is it?"));
    assert!(!only_quotes("The person likes beans and chapati.", "beans and chapati"), "no one says it");
    assert!(!only_quotes("The bakery is called 'Pika Pika'.", "Pika Pika"), "a name, not a quote");
    assert!(!only_quotes("Wanjiru said the shop opens at 9 on Saturdays, after the market.", "the shop opens at 9"), "says more");
    assert!(!only_quotes("Otieno takes two sugars.", "I take two sugars"), "said in other words");
}

#[test]
fn a_preference_is_about_it() {
    assert!(is_preference("preference", "A person prefers Fren to keep answers short."));
    assert!(is_preference("preference", "Pebble keeps answers short."), "an older memory, from its name before");
    assert!(!is_preference("preference", "The person likes beans, chapati, rice, and beef."));
    assert!(!is_preference("fact", "Wanjiru loves football."));
}

fn new_fact(kind: &str, text: &str, vector: [f32; 2], replaces: Option<Replaces>) -> NewFact {
    NewFact {
        kind: kind.into(),
        text: text.into(),
        evidence: "they said so".into(),
        at: 0,
        vector: vector.to_vec(),
        replaces,
        ends_at: None,
    }
}

#[test]
fn a_new_fact_meets_the_kept_ones_and_those_learned_before_it() {
    let store = Store::in_memory().unwrap();
    let id = store.start_conversation(0).unwrap();
    let old = store.add_fact("fact", "Otieno takes no sugar.", "no sugar", id, 1, &[1.0, 0.0]).unwrap();
    let preference = store.add_fact("preference", "Fren keeps answers short.", "keep it short", id, 1, &[1.0, 0.0]).unwrap();
    let mut learning = Learning::new(&store).unwrap();
    assert_eq!(learning.nearest("fact", &[1.0, 0.0]), Some((1.0, Replaces::Kept(old), "Otieno takes no sugar.".into())));
    learning.add(new_fact("fact", "Otieno takes two sugars.", [0.8, 0.6], Some(Replaces::Kept(old))));
    let nearest = |learning: &Learning, kind| learning.nearest(kind, &[1.0, 0.0]).map(|(_, which, _)| which);
    assert_eq!(nearest(&learning, "fact"), Some(Replaces::New(0)), "the one it replaced is out of the running");
    learning.add(new_fact("fact", "Otieno takes three sugars.", [0.8, 0.6], Some(Replaces::New(0))));
    assert_eq!(nearest(&learning, "fact"), Some(Replaces::New(1)));
    assert_eq!(nearest(&learning, "preference"), Some(Replaces::Kept(preference)), "kinds don't mix");

    assert_eq!(learning.write(&store, id).unwrap(), 2);
    let current: Vec<String> = store.current_facts("fact", 10).unwrap().into_iter().map(|(_, text, ..)| text).collect();
    assert_eq!(current, ["Otieno takes three sugars."]);
    let chain: Vec<(String, Option<i64>)> = store.facts(10).unwrap().into_iter().map(|f| (f.text, f.replaced_by)).collect();
    assert!(chain.contains(&("Otieno takes no sugar.".into(), Some(old + 2))), "{chain:?}");
    assert!(chain.contains(&("Otieno takes two sugars.".into(), Some(old + 3))), "{chain:?}");
}

#[test]
fn writes_the_transcript() {
    let turns = [
        turn(Speaker::Person, "Go to the red tent.", None),
        turn(Speaker::Ukoo, "I can't move yet.", Some(r#"[{"skill":"drive_to","target":"red_tent"}]"#)),
        turn(Speaker::Person, "Okay.", None),
        turn(Speaker::Ukoo, "Anything else?", Some("[]")),
    ];
    assert_eq!(
        parts(&turns, &TimeZone::UTC),
        ["Person: Go to the red tent.\nFren: I can't move yet. (skills: drive_to red_tent)\nPerson: Okay.\nFren: Anything else?\n"]
    );
}

#[test]
fn drops_dates_nobody_said() {
    let said = "Person: We had a meeting on Friday. Call the vet tomorrow (Thursday 29 October). The demo is November 12th.\n";
    assert_eq!(keep_said_dates("A meeting on Friday (2023-04-28) went well.", said), "A meeting on Friday went well.");
    assert_eq!(keep_said_dates("A meeting on Friday (28 October 2026) went well.", said), "A meeting on Friday went well.");
    assert_eq!(keep_said_dates("Baraka returns on Sunday 25 October 2026.", said), "Baraka returns on Sunday.");
    assert_eq!(keep_said_dates("Call the vet on Thursday (29 October).", said), "Call the vet on Thursday (29 October).");
    assert_eq!(keep_said_dates("The demo is on 12 November.", said), "The demo is on 12 November.");
}

#[test]
fn a_day_said_alone_is_in_the_month_said_around_it() {
    let said = "Fren: Zawadi turns five on 20 November.\nPerson: No, it's the 21st.\n";
    let right = "Zawadi's birthday is on the 21st of November.";
    assert_eq!(dates_said(right, said).as_deref(), Some(right));
    assert_eq!(dates_said("Zawadi's birthday is on the 3rd of December.", said), None, "a cut that leaves it hanging");
    assert_eq!(dates_said("Baraka is back on Sunday 25 October 2026.", said).as_deref(), Some("Baraka is back on Sunday."));
}

#[test]
fn cuts_long_conversations_into_parts() {
    let long = "word ".repeat(600);
    let turns: Vec<Turn> = (0..5).map(|_| turn(Speaker::Person, &long, None)).collect();
    let parts = parts(&turns, &TimeZone::UTC);
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|p| p.len() <= PART_CHARS));
}

#[tokio::test]
async fn a_long_conversation_keeps_every_part() {
    let (llama, script) = Client::scripted(&[
        r#"{"summary": "They asked about quantum computers.", "gist": "talked about quantum computers", "facts": []}"#,
        r#"{"summary": "They said they were going house hunting.", "gist": "talked about house hunting.", "facts": []}"#,
    ]);
    let (body, can) = (ukoo_core::contract::Body::Nothing, ukoo_core::contract::Abilities::default());
    let mind = Mind::new(&llama, "scripted", body, can).await.unwrap();
    let store = Store::in_memory().unwrap();
    let id = store.start_conversation(0).unwrap();
    let long = "word ".repeat(1_200);
    for at in 0..2 {
        store.add_turn(id, at, Speaker::Person, &long, None).unwrap();
    }
    store.end_conversation(id).unwrap();
    summarize(&store, &llama, &mind, "scripted", id).await.unwrap();
    let kept = store.conversation(id).unwrap().unwrap();
    // its summary kept only the second part.
    assert_eq!(kept.summary.as_deref(), Some("They asked about quantum computers. They said they were going house hunting."));
    assert_eq!(kept.gist.as_deref(), Some("talked about quantum computers; talked about house hunting"));
    let sent = script.lock().unwrap().sent.clone();
    assert!(sent.iter().flatten().all(|(_, content)| !content.contains("quantum")), "the second part isn't read with the first's summary");
}

/// The facts current once a conversation of `lines` (theirs, then Fren's) is summarized, with the Mind writing `facts`
/// and calling a new fact like a kept one an update.
async fn summarized(store: &Store, lines: &[(&str, &str)], facts: &[(&str, &str)]) -> Vec<String> {
    let facts: Vec<Value> =
        facts.iter().map(|(text, evidence)| json!({ "kind": "fact", "text": text, "evidence": evidence, "lasts": "not said" })).collect();
    let written = json!({ "summary": "They talked.", "gist": "talked", "facts": facts }).to_string();
    let (llama, _) = Client::scripted(&[written.as_str(), r#"{"answer": "updated"}"#]);
    let mind = Mind::new(&llama, "scripted", ukoo_core::contract::Body::Nothing, Default::default()).await.unwrap();
    let id = store.start_conversation(0).unwrap();
    for (at, (theirs, its)) in (0..).step_by(2).zip(lines) {
        store.add_turn(id, at, Speaker::Person, theirs, None).unwrap();
        store.add_turn(id, at + 1, Speaker::Ukoo, its, None).unwrap();
    }
    store.end_conversation(id).unwrap();
    summarize(store, &llama, &mind, "scripted", id).await.unwrap();
    store.current_facts("fact", 10).unwrap().into_iter().map(|(_, text, ..)| text).collect()
}

#[tokio::test]
async fn its_own_answer_isnt_kept_as_their_fact() {
    let (told, answer) = ("Wanjiku in finance handles the Kibo Foods invoices.", "Typically, you need 30 days' notice to end it.");
    let lines = [(told, "Got it."), ("How much notice do we need to give to end the Kibo Foods agreement?", answer)];
    let facts = [(told, told), (answer, "How much notice do we need to give")];
    assert_eq!(summarized(&Store::in_memory().unwrap(), &lines, &facts).await, [told]);
}

#[tokio::test]
async fn a_correction_of_what_it_recalled_is_theirs() {
    let lines = [("Any plans this month?", "Zawadi turns five on 20 November."), ("No, it's the 21st of November.", "Sorry!")];
    // The Mind cites their correction, or the line of Fren's it puts right.
    for evidence in ["No, it's the 21st of November", "Zawadi turns five on 20 November"] {
        let store = Store::in_memory().unwrap();
        let before = store.start_conversation(0).unwrap();
        store.add_fact("fact", "Zawadi turns five on 20 November.", "Zawadi turns five on 20 November", before, 0, &[1.0, 0.0]).unwrap();
        store.end_conversation(before).unwrap();
        let facts = [("Zawadi turns five on 21 November.", evidence)];
        assert_eq!(summarized(&store, &lines, &facts).await, ["Zawadi turns five on 21 November."], "cited {evidence:?}");
    }
}

#[tokio::test]
async fn a_fact_of_only_what_they_asked_or_left_hanging_isnt_kept() {
    let lines = [("How long should I boil eggs for soft yolks?", "About six minutes."), ("I'm cooking on Saturday.", "Nice!")];
    // First, so that either of the others, if kept, replaces it.
    let facts = [
        ("Person is cooking on Saturday.", "I'm cooking on Saturday"),
        ("Person asked about boiling eggs for soft yolks.", "How long should I boil eggs for soft yolks?"),
        ("Person is cooking on 7 March.", "I'm cooking on Saturday"),
    ];
    assert_eq!(summarized(&Store::in_memory().unwrap(), &lines, &facts).await, ["Person is cooking on Saturday."]);
}
