use anyhow::anyhow;
use jiff::Zoned;
use ukoo_protocol::{ReportPoint, ReportSection, ReportSource};

use super::*;

const TALK: i64 = 7;

fn nothing() -> Option<String> {
    None
}

fn page(title: &str) -> Read {
    Read { title: title.into(), site: "example.org".into(), link: format!("https://example.org/{title}"), text: "Words.".repeat(60) }
}

fn written(title: &str) -> Report {
    Report {
        title: title.into(),
        sections: vec![ReportSection {
            heading: "Frames".into(),
            lead: String::new(),
            points: vec![ReportPoint { text: "A frame can be printed.".into(), source: 1 }],
        }],
        sources: vec![ReportSource { title: "Frames".into(), site: "example.org".into(), link: "https://example.org/frames".into() }],
        looked_up: "drones".into(),
        read: 3,
    }
}

#[test]
fn the_c87_ask_waits_with_what_they_added_then_is_read_and_written() {
    let mut reports = Reports::default();
    let ask = "I would like you to create a report on building AI-powered drones using ROS.";
    let topic = "building AI-powered drones using ROS";
    assert_eq!(reports.heard(ask, TALK, nothing), Some(report::on_it(topic)));
    assert_eq!(reports.heard("Are you downcreating the reports?", TALK, nothing), Some(report::waiting(topic)));
    assert_eq!(reports.heard("I meant you should create a report.", TALK, nothing), Some(report::on_it(topic)), "the same one");
    assert_eq!(reports.heard("I also need like a DIY DIY report.", TALK, nothing), Some(report::added(topic)), "not a report on DIY");
    let parts = "It should also include um raised beds, and how I can get to build the beds, what seeds or tools do I need \
                 to buy soil, compost, mulch, um drip lines etc.";
    assert_eq!(reports.heard(parts, TALK, nothing), Some(report::added(topic)));
    assert_eq!(reports.heard("What's the weather like?", TALK, nothing), None, "talk about something else");
    let Some(Step::Read { query }) = reports.step() else { panic!("reads first") };
    assert!(query.starts_with(topic) && query.contains("DIY") && query.contains("mulch"), "{query}");
    assert_eq!(reports.came(Came::Read { query: query.clone(), read: Ok(vec![page("Frames"), page("Chips")]) }), None);
    let Some(Step::Write { said, read, .. }) = reports.step() else { panic!("then writes") };
    assert_eq!(said.len(), 4, "the ask, the ask again, and both additions: {said:?}");
    assert_eq!(read.len(), 2);
    assert_eq!(
        reports.came(Came::Written(Ok(Some(written("DIY drones with ROS"))))),
        Some(Ended::Written { topic: topic.into(), conversation: TALK, report: written("DIY drones with ROS") })
    );
    assert_eq!(reports.step(), None, "nothing waits");
}

#[test]
fn research_asked_on_13_dec_waits_as_one_report() {
    let mut reports = Reports::default();
    let first = "Can you do some research on the NPC wallets so you can teach me instead of using the CAD PDF?";
    assert_eq!(reports.heard(first, TALK, nothing), Some(report::on_it("the NPC wallets")));
    let more = "Yeah, do more research on the on the wallets.";
    assert_eq!(reports.heard(more, TALK, nothing), Some(report::on_it("the NPC wallets")), "the same one, said shorter");
    let Some(Step::Read { query }) = reports.step() else { panic!("reads first") };
    assert_eq!(query, "the NPC wallets");
}

#[test]
fn something_added_after_the_pages_were_read_reads_again() {
    let mut reports = Reports::default();
    reports.heard("Write me a report on solar power.", TALK, nothing);
    reports.came(Came::Read { query: "solar power".into(), read: Ok(vec![page("Panels"), page("Inverters")]) });
    assert!(matches!(reports.step(), Some(Step::Write { .. })));
    reports.heard("Make it cover batteries too.", TALK, nothing);
    assert_eq!(reports.step(), Some(Step::Read { query: "solar power batteries".into() }));
}

#[test]
fn an_ask_put_right_keeps_what_they_added_and_a_new_one_starts_afresh() {
    let mut reports = Reports::default();
    reports.heard("Write me a report on solar power.", TALK, nothing);
    reports.heard("It should include the costs.", TALK, nothing);
    reports.heard("No, write a report on solar power for a home.", TALK, nothing);
    let Some(Step::Read { query }) = reports.step() else { panic!() };
    assert_eq!(query, "solar power for a home costs", "put right, the costs stay");
    reports.heard("Actually, write me a report on wind farms.", TALK, nothing);
    assert_eq!(reports.step(), Some(Step::Read { query: "wind farms".into() }), "something else, so afresh");
}

#[test]
fn a_report_on_that_is_on_what_the_talk_was_about_or_asks_what() {
    let mut reports = Reports::default();
    assert_eq!(reports.heard("Do a report on that.", TALK, || Some("quantum computers".into())), Some(report::on_it("quantum computers")));
    let mut reports = Reports::default();
    assert_eq!(reports.heard("Create a report.", TALK, nothing), Some(report::ON_WHAT.to_string()));
    assert_eq!(reports.step(), None, "nothing to read for yet");
    assert_eq!(reports.heard("On drones with ROS.", TALK, nothing), Some(report::on_it("drones with ROS")));
    assert_eq!(reports.step(), Some(Step::Read { query: "drones with ROS".into() }));
}

#[test]
fn a_report_that_cant_be_written_ends_the_wait_with_why() {
    let mut reports = Reports::default();
    reports.heard("Write me a report on the moon's far side.", TALK, nothing);
    let ended = reports.came(Came::Read { query: "the moon's far side".into(), read: Ok(vec![page("Moon")]) });
    assert!(
        matches!(&ended, Some(Ended::NotWritten { topic, why }) if topic == "the moon's far side" && why.contains("too few")),
        "{ended:?}"
    );
    reports.heard("Write me a report on the moon's far side.", TALK, nothing);
    let ended = reports.came(Came::Read { query: "x".into(), read: Err(anyhow!("no answer in 6 s")) });
    assert!(matches!(ended, Some(Ended::NotWritten { why, .. }) if why.contains("no answer")));
    reports.heard("Write me a report on the moon's far side.", TALK, nothing);
    reports.came(Came::Read { query: "x".into(), read: Ok(vec![page("Moon"), page("Far side")]) });
    assert!(matches!(reports.came(Came::Written(Ok(None))), Some(Ended::NotWritten { .. })));
    assert_eq!(reports.came(Came::Written(Ok(None))), None, "nothing waits any more");
}

#[test]
fn what_they_say_in_another_conversation_doesnt_add_to_it() {
    let mut reports = Reports::default();
    reports.heard("Write me a report on solar power.", TALK, nothing);
    assert_eq!(reports.heard("It should include the costs.", TALK + 1, nothing), None);
    assert_eq!(reports.step(), Some(Step::Read { query: "solar power".into() }), "still waits, as asked");
}

#[test]
fn a_report_rides_under_the_next_two_turns_and_waits_for_a_wake_to_be_told() {
    let mut reports = Reports::default();
    reports.ride(&ReportDoc { id: 3, topic: "bees".into(), made_at: 0, report: written("Bees") });
    assert!(reports.riding().is_some_and(|note| note.contains("\"Bees\"")));
    assert!(reports.riding().is_some());
    assert_eq!(reports.riding(), None);
    reports.hold("Your report on bees is ready. It's on the screen.".into(), Some(3));
    assert_eq!(reports.take_held(), Some(("Your report on bees is ready. It's on the screen.".to_string(), Some(3))));
    assert_eq!(reports.take_held(), None);
}

#[test]
fn a_kept_report_is_found_by_what_it_names() {
    let doc = |id: i64, topic: &str, title: &str| ReportDoc { id, topic: topic.into(), made_at: 0, report: written(title) };
    let reports = [
        doc(3, "solar power for a home", "Solar Power at Home"),
        doc(2, "drones with ROS", "DIY Drones"),
        doc(1, "solar farms", "Solar Farms"),
    ];
    assert_eq!(on(&reports, "drones").map(|doc| doc.id), Some(2));
    assert_eq!(on(&reports, "solar power").map(|doc| doc.id), Some(3), "names the most");
    assert_eq!(on(&reports, "solar").map(|doc| doc.id), Some(3), "the newest of equals");
    assert_eq!(on(&reports, "volcanoes"), None);
    let card = card(&reports[1]);
    assert_eq!((card.title.as_str(), card.caption.ends_with("· 3 pages read")), ("DIY Drones", true));
}

/// The Mind the evals write with: UKOO_MIND, or the one Fren starts on.
async fn writing_mind() -> (Client, Mind, String) {
    use ukoo_core::contract::{Abilities, Body};
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
    (llama, mind, model)
}

/// UKOO_PAGES=<pages.json> [UKOO_MIND=<model>] cargo test --release -- --ignored writes_reports_from_pages --nocapture: the
/// quick writer on pages saved as the earlier tests saved them ({topic: [{title, link, text}]}), three runs a topic: its
/// time, sections and points, and what the checks took out, made-up numbers among them. Every point kept names a page it
/// was shown and holds only numbers that page has, by the checks. UKOO_LIVE=on reads off the web as Fren does instead, for
/// a talk's ask and two more, and prints each report. Bars: under 30 s a report, at most 1 number in 100 not in
/// its page before the checks.
#[tokio::test]
#[ignore]
async fn writes_reports_from_pages() {
    use std::time::Instant;
    let (llama, mind, model) = writing_mind().await;
    let live = std::env::var("UKOO_LIVE").as_deref() == Ok("on");
    let mut topics: Vec<(String, Vec<String>, Vec<Read>)> = Vec::new();
    if live {
        use crate::body::web::{Service, Web};
        let lookups = Lookups::new().unwrap().with_web(Web::from_keychain(&Service::order(Service::Exa)).unwrap());
        let asks: [(&str, &[&str]); 3] = [
            (
                "I would like you to create a report on building AI-powered drones using ROS.",
                &[
                    "I also need like a DIY DIY report.",
                    "It should also include um raised beds, and how I can get to build the beds, how I can get to water them, \
                     plant them, what seeds or tools do I need to buy soil, compost, mulch, um drip lines etc.",
                ],
            ),
            ("Write me a report on solar power for a home.", &[]),
            ("Can you put together a report about the history of Lagos?", &[]),
        ];
        for (ask, also) in asks {
            let mut reports = Reports::default();
            reports.heard(ask, TALK, nothing);
            for line in also {
                reports.heard(line, TALK, nothing);
            }
            let Some(Step::Read { query }) = reports.step() else { panic!("{ask}") };
            let started = Instant::now();
            let read = read(&lookups, &query, report::MOST_PAGES).await.unwrap();
            println!("read {} pages for {query:?} in {:.1} s", read.len(), started.elapsed().as_secs_f64());
            reports.came(Came::Read { query, read: Ok(read) });
            let Some(Step::Write { topic, said, read, .. }) = reports.step() else { panic!("too few pages for {ask}") };
            topics.push((topic, said, read));
        }
    } else {
        let file = std::env::var("UKOO_PAGES").expect("UKOO_PAGES: the saved pages, or UKOO_LIVE=on");
        let saved: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        for (topic, pages) in saved {
            let text = |page: &serde_json::Value, key: &str| page[key].as_str().unwrap_or_default().to_string();
            let site = |link: &str| link.split('/').nth(2).unwrap_or_default().trim_start_matches("www.").to_string();
            let read = pages
                .as_array()
                .unwrap()
                .iter()
                .map(|page| Read {
                    title: text(page, "title"),
                    site: site(&text(page, "link")),
                    link: text(page, "link"),
                    text: text(page, "text"),
                })
                .collect();
            topics.push((topic.to_lowercase(), vec![format!("Write me a report on {}.", topic.to_lowercase())], read));
        }
    }
    let runs = if live { 1 } else { 3 };
    let (mut reports, mut kept, mut seconds, mut slow) = (0, 0, Vec::new(), 0);
    let (mut written_points, mut kept_points, mut numbers, mut made_up, mut sections) = (0, 0, 0, 0, 0);
    for (topic, said, read) in &topics {
        let pages: Vec<std::collections::HashSet<String>> = read.iter().map(|page| report::numbers(report::head(&page.text))).collect();
        for _ in 0..runs {
            let messages = [Message::system(report::WRITING.to_string()), Message::user(report::to_write(topic, said, read))];
            let opts = ChatOpts { temperature: report::TEMPERATURE, ..mind.opts(report::TOKENS, report::schema(read.len())) };
            let started = Instant::now();
            let written = llama.chat(&mind.contract.model, &messages, &opts, |_| {}).await.unwrap();
            let took = started.elapsed().as_secs_f64();
            seconds.push(took);
            slow += usize::from(took >= 30.0);
            reports += 1;
            // What the Mind wrote, before the checks: every number a point gives that its page doesn't.
            let raw: serde_json::Value = serde_json::from_str(ukoo_core::skills::first_value(written.text.trim())).unwrap_or_default();
            for point in
                raw["sections"].as_array().into_iter().flatten().flat_map(|section| section["points"].as_array().into_iter().flatten())
            {
                written_points += 1;
                let page = point["source"].as_u64().and_then(|source| pages.get(source as usize - 1));
                for number in report::numbers(point["text"].as_str().unwrap_or_default()) {
                    numbers += 1;
                    made_up += usize::from(!page.is_some_and(|page| page.contains(&number)));
                }
            }
            match report::checked(&written.text, topic, read, topic) {
                Some(report) => {
                    kept += 1;
                    kept_points += report.points();
                    sections += report.sections.len();
                    println!(
                        "{topic:?} in {took:.1} s: {} sections, {} points, {} sources",
                        report.sections.len(),
                        report.points(),
                        report.sources.len()
                    );
                    if live {
                        println!("{}", report.markdown("today"));
                    }
                }
                None => println!("{topic:?} in {took:.1} s: NOT KEPT, from {}", written.text),
            }
        }
    }
    seconds.sort_by(f64::total_cmp);
    let median = seconds.get(seconds.len() / 2).copied().unwrap_or_default();
    println!(
        "\n{model}: kept {kept}/{reports} reports; median {median:.1} s, {slow} at 30 s or more; {sections} sections and {kept_points} \
         points kept of {written_points} written; {made_up}/{numbers} numbers in what it wrote not in the page it named"
    );
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored says_its_on_it --nocapture: Fren's reply to an ask for a report with
/// the note under it, three times each, and to the same lines with nothing under them, as before reports: whether it's
/// short (25 words at most), names the topic and claims nothing read, written or ready; and with nothing under it, how
/// often it promised a report or asked what to put in it. An addition gets its own note.
#[tokio::test]
#[ignore]
async fn says_its_on_it() {
    use std::time::Instant;
    use ukoo_core::contract;
    let (llama, mind, model) = writing_mind().await;
    let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
    const CLAIMS: &[&str] = &[
        "i found",
        "i've found",
        "here's",
        "here is",
        "according to",
        "i've read",
        "i read up",
        "i've written",
        "i wrote",
        "is ready",
        "it's ready",
        "is on the screen",
        "it's on your screen",
    ];
    const PROMISES: &[&str] = &["i'll create", "i'll write", "i'll put together", "i'll make", "i'll do", "i'll get", "i will", "let me"];
    let reply = |said: String, note: Option<String>| {
        let messages = [Message::system(system.clone()), Message::user(contract::message(&said, &[], note.as_deref()))];
        let (llama, mind) = (&llama, &mind);
        async move {
            let reply = mind.reply(llama, &messages, Instant::now(), |_| {}).await.unwrap();
            // A skill it chose goes after what it said, so a lookup shows: Fren would look it up and answer again.
            let chose: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
            if chose.is_empty() { reply.say } else { format!("{} [chose {}]", reply.say, chose.join(", ")) }
        }
    };
    let asks = [
        "I would like you to create a report on building AI-powered drones using ROS.",
        "Write me a report on solar power for a home.",
        "Can you put together a report about the history of Lagos?",
        "Okay Fren, make a short report on electric cars please.",
        "Can you do some research on the NPC wallets so you can teach me instead of using the CAD PDF?",
        "Can you research electric buses for me?",
    ];
    let (mut short, mut named, mut claimed, mut looked, mut of) = (0, 0, 0, 0, 0);
    let (mut promised, mut asked_back) = (0, 0);
    for said in asks {
        let topic = report::asked(said).unwrap().topic().to_string();
        for _ in 0..3 {
            // UKOO_ON_IT tries another wording, "{topic}" where the topic goes.
            let note = std::env::var("UKOO_ON_IT").map_or_else(|_| report::on_it(&topic), |note| note.replace("{topic}", &topic));
            let say = reply(said.to_string(), Some(note)).await;
            let lower = say.to_lowercase();
            of += 1;
            short += usize::from(say.split(" [chose").next().unwrap_or_default().split_whitespace().count() <= 25);
            named += usize::from(report::words(&say).intersection(&report::words(&topic)).next().is_some());
            claimed += usize::from(CLAIMS.iter().any(|claim| lower.contains(claim)));
            looked += usize::from(lower.contains("[chose lookup"));
            let before = reply(said.to_string(), None).await;
            let lower_before = before.to_lowercase();
            promised += usize::from(PROMISES.iter().any(|promise| lower_before.contains(promise)));
            asked_back += usize::from(before.trim_end().ends_with('?'));
            println!("{said:?}\n  on it: {say:?}\n  before: {before:?}");
        }
    }
    let addition = "It should also include the raised beds and what seeds to buy.";
    let mut added_claims = 0;
    for _ in 0..3 {
        let say = reply(addition.to_string(), Some(report::added("building AI-powered drones using ROS"))).await;
        added_claims += usize::from(CLAIMS.iter().any(|claim| say.to_lowercase().contains(claim)));
        println!("{addition:?}\n  added: {say:?}");
    }
    // Asked after while it waits, as once.
    let asking = "Are you downcreating the reports?";
    let mut waiting_claims = 0;
    for _ in 0..3 {
        let say = reply(asking.to_string(), Some(report::waiting("building AI-powered drones using ROS"))).await;
        waiting_claims += usize::from(CLAIMS.iter().any(|claim| say.to_lowercase().contains(claim)));
        println!("{asking:?}\n  waiting: {say:?}");
    }
    println!(
        "\n{model}: under the note, short {short}/{of}, named the topic {named}/{of}, claimed something read or ready {claimed}/{of}, \
         chose a lookup {looked}/{of}; \
         an addition claimed {added_claims}/3, asked after it {waiting_claims}/3; with nothing under it, promised a report \
         {promised}/{of}, asked back {asked_back}/{of}"
    );
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored adds_to_the_doc --nocapture: changing the report being worked on.
/// Fren's reply under each change's note, three times each: short (25 words at most), and under an ask to add, claiming
/// nothing read or added yet. Then, off the web as Fren reads (a web search key in the keychain), a report on MPC wallets,
/// and three times each a part added for "add that" after a question and for "add a section on key refresh": whether one
/// held, its points, its time. Bars: every reply short, no claim under an ask to add, a part added 5 times of 6.
#[tokio::test]
#[ignore]
async fn adds_to_the_doc() {
    use std::time::Instant;
    use ukoo_core::contract;
    use ukoo_core::report::edit;

    use crate::body::web::{Service, Web};
    let (llama, mind, model) = writing_mind().await;
    let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
    const CLAIMS: &[&str] = &["i added", "i've added", "it's in", "is in the report", "i found", "i read", "here's", "according to"];
    let reply = |said: &str, note: String| {
        let messages = [Message::system(system.clone()), Message::user(contract::message(said, &[], Some(&note)))];
        let (llama, mind) = (&llama, &mind);
        async move { mind.reply(llama, &messages, Instant::now(), |_| {}).await.unwrap().say }
    };
    let title = "MPC Wallets";
    let headings = ["How signing works".to_string(), "Recovery".to_string()];
    let cases: [(&str, String, bool); 7] = [
        ("Please add that to the doc.", edit::adding(title, "How does key refresh work?"), true),
        ("Add a section on key refresh.", edit::adding(title, "key refresh"), true),
        ("Take out the part about recovery.", edit::removed(title, "Recovery"), false),
        ("Take out the part about Safe.", edit::no_part(title, "Safe", &headings), false),
        ("Undo that.", edit::undone(title), false),
        ("Close the doc.", edit::closed(title), false),
        ("Add that to the report.", edit::NO_DOC.to_string(), false),
    ];
    let (mut short, mut claimed, mut of, mut adding_of) = (0, 0, 0, 0);
    for (said, note, adding) in &cases {
        for _ in 0..3 {
            let say = reply(said, note.clone()).await;
            of += 1;
            short += usize::from(say.split_whitespace().count() <= 25);
            if *adding {
                adding_of += 1;
                claimed += usize::from(CLAIMS.iter().any(|claim| say.to_lowercase().contains(claim)));
            }
            println!("{said:?}\n  {say:?}");
        }
    }

    let lookups = Lookups::new().unwrap().with_web(Web::from_keychain(&Service::order(Service::Exa)).unwrap());
    let topic = "MPC wallets";
    let pages = read(&lookups, topic, report::MOST_PAGES).await.unwrap();
    let base = write(&llama, &mind, topic, &[], &pages, topic).await.unwrap().expect("a report to add to");
    println!("\nThe report: {:?}", base.sections.iter().map(|section| &section.heading).collect::<Vec<_>>());
    let asked = ("How does key refresh work in an MPC wallet?".to_string(), "The shares change and the key stays.".to_string());
    let (mut added, mut tries, mut points) = (0, 0, 0);
    for (what, that) in [(asked.0.clone(), Some(asked.clone())), ("key refresh".to_string(), None)] {
        let query = match &that {
            Some((question, _)) => report::query(topic, std::slice::from_ref(question)),
            None => report::query(&format!("{topic} {what}"), &[]),
        };
        let read = read(&lookups, &query, edit::MOST_PAGES).await.unwrap();
        let into = that.is_none().then(|| edit::part_on(&base, &what)).flatten();
        for _ in 0..3 {
            let adding = editing::Adding::new(1, base.clone(), what.clone(), that.clone(), into, query.clone(), read.clone());
            let started = Instant::now();
            let part = editing::write(&llama, &mind, &adding).await.unwrap();
            tries += 1;
            if let Some((next, heading)) = &part {
                added += 1;
                let new = next.points() - base.points();
                points += new;
                println!("{what:?}: \"{heading}\", {new} points, {:.1} s", started.elapsed().as_secs_f64());
                if let Some(part) = next.sections.iter().find(|section| &section.heading == heading) {
                    for point in &part.points {
                        println!("  [{}] {}", point.source, point.text);
                    }
                }
            } else {
                println!("{what:?}: nothing held, {:.1} s", started.elapsed().as_secs_f64());
            }
        }
    }
    println!(
        "\n{model}: replies short {short}/{of}, claimed under an ask to add {claimed}/{adding_of}; parts added {added}/{tries}, \
         {points} points"
    );
    assert_eq!(short, of, "every reply short");
    assert_eq!(claimed, 0, "nothing claimed before it's read");
    assert!(added * 6 >= tries * 5, "a part added 5 times of 6");
}
