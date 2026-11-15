//! What the Mind reads, for every body, set of abilities and person, and each culture with no body: the system prompt and the reply's schema, and each
//! skill as memory keeps it and as the summarizer reads it. Compared with `tests/contract.txt`, so a change to what the
//! Mind reads shows up as a diff there, and that is a contract change: a new VERSION and the evals. Then
//! `UKOO_ACCEPT=on cargo test -p ukoo-core --test contract` writes the file anew.

use std::collections::HashMap;
use std::path::Path;

use jiff::Zoned;
use ukoo_core::contract::{Abilities, Body, Contract, MODEL};
use ukoo_core::culture::Culture;
use ukoo_core::skills::{DriveDirection, Lasts, LookDirection, ShowKind, Skill, Speed, Switch, TurnDirection};

const PLACES: &[&str] = &["red_tent", "blue_tent", "fire_pit", "water_tank", "charging_dock", "user"];

fn rover(skills: &[&str]) -> Body {
    Body::Rover { skills: skills.iter().map(ToString::to_string).collect(), places: PLACES.iter().map(ToString::to_string).collect() }
}

/// Every body the engine or bench gives the Mind, and the edges: a rover with no skills, and one with a skill nobody knows.
fn bodies() -> Vec<(&'static str, Body)> {
    vec![
        ("no body", Body::Nothing),
        ("the simulator's rover", rover(&["drive_to", "drive", "turn", "stop"])),
        ("bench's rover", rover(&["drive_to", "drive", "turn", "stop", "scan", "look"])),
        ("every body skill", rover(&["drive_to", "drive", "turn", "stop", "scan", "look", "show"])),
        ("a rover with no skills", rover(&[])),
        ("a rover with an unknown skill", rover(&["fly"])),
    ]
}

fn abilities(bits: u8) -> (Abilities, String) {
    let can = Abilities { hear: bits & 1 != 0, see: bits & 2 != 0, show: bits & 4 != 0 };
    let named: Vec<&str> =
        [("hears", can.hear), ("sees", can.see), ("shows", can.show)].into_iter().filter_map(|(name, on)| on.then_some(name)).collect();
    (can, if named.is_empty() { "nothing more".to_string() } else { named.join(", ") })
}

/// A titled section, or a pointer to the first one with the same text.
fn section(out: &mut String, first: &mut HashMap<String, String>, title: String, text: String) {
    out.push_str(&format!("=== {title}\n"));
    match first.get(&text) {
        Some(earlier) => out.push_str(&format!("(the same as: {earlier})\n\n")),
        None => {
            out.push_str(&text);
            out.push_str("\n\n");
            first.insert(text, title);
        }
    }
}

fn render() -> String {
    let now: Zoned = "2026-11-13T09:00[UTC]".parse().unwrap();
    let people: [(&str, Vec<String>, Vec<String>); 2] = [
        ("nobody known", Vec::new(), Vec::new()),
        (
            "someone known",
            vec!["The person's name is Sam and they're learning to cook.".to_string()],
            vec!["Keep replies short in the morning.".to_string()],
        ),
    ];
    let (mut out, mut first) = (String::new(), HashMap::new());
    for i in 0..bodies().len() {
        for bits in 0..8 {
            let (body_name, body) = bodies().swap_remove(i);
            let (can, can_name) = abilities(bits);
            let contract = Contract { model: MODEL.to_string(), body, can, culture: Culture::Default };
            for (who, profile, preferences) in &people {
                let prompt = contract.system_prompt(&now, preferences, profile);
                section(&mut out, &mut first, format!("{body_name} · {can_name} · {who} · prompt"), prompt);
            }
            let schema = serde_json::to_string_pretty(&contract.schema()).unwrap();
            section(&mut out, &mut first, format!("{body_name} · {can_name} · schema"), schema);
        }
    }
    // A culture changes only the talk rules' examples, which only Fren with no body reads.
    for culture in Culture::ALL.into_iter().filter(|culture| *culture != Culture::Default) {
        let (can, can_name) = abilities(0b101);
        let contract = Contract { model: MODEL.to_string(), body: Body::Nothing, can, culture };
        for (who, profile, preferences) in &people {
            let prompt = contract.system_prompt(&now, preferences, profile);
            section(&mut out, &mut first, format!("no body · {can_name} · {who} · {} · prompt", culture.name()), prompt);
        }
    }
    let skills = [
        Skill::DriveTo { target: "red_tent".into() },
        Skill::Drive { direction: DriveDirection::Forward, meters: 1.5 },
        Skill::Turn { direction: TurnDirection::Left, degrees: 90 },
        Skill::Stop {},
        Skill::Scan {},
        Skill::Sleep {},
        Skill::Pace { speed: Speed::Slower },
        Skill::Chatty { mode: Switch::On },
        Skill::Rule { rule: "Call me Sam.".into(), lasts: Lasts::Always },
        Skill::Look { direction: Some(LookDirection::Left) },
        Skill::Look { direction: None },
        Skill::Show { kind: ShowKind::Map, query: Some("Nairobi".into()) },
        Skill::Show { kind: ShowKind::Camera, query: None },
        Skill::Lookup { query: "physical AI".into() },
    ];
    let kept: Vec<String> = skills.iter().map(|skill| format!("{}  ·  {skill}", serde_json::to_string(skill).unwrap())).collect();
    section(&mut out, &mut first, "each skill as memory keeps it · as the summarizer reads it".to_string(), kept.join("\n"));
    out
}

#[test]
fn what_the_mind_reads_is_as_kept() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contract.txt");
    let now = render();
    if std::env::var("UKOO_ACCEPT").is_ok_and(|on| on == "on") {
        std::fs::write(&path, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&path).expect("no tests/contract.txt yet: UKOO_ACCEPT=on writes it");
    if kept == now {
        return;
    }
    let (at, was, is) = match kept.lines().zip(now.lines()).enumerate().find(|(_, (was, is))| was != is) {
        Some((at, (was, is))) => (at + 1, was, is),
        None => (kept.lines().count().min(now.lines().count()) + 1, "(the end)", "(more)"),
    };
    panic!(
        "what the Mind reads changed at line {at} of tests/contract.txt:\n  kept: {was}\n  now:  {is}\nThat's a contract change: a new \
         VERSION and the evals, then UKOO_ACCEPT=on cargo test -p ukoo-core --test contract keeps it."
    );
}
