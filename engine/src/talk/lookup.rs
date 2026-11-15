//! Looking something up when asked, during the turn: the opening of the best Wikipedia page and the top stories in the
//! news, asked at once and each given IN_TIME, with the face looking meanwhile. Only the words looked up leave the
//! computer. What the words ask and what the Mind reads of the answer are `ukoo-core`'s (`lookup`).

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use ukoo_core::lookup::{self, Earlier, Found, Headline, Lookup, Outcome, Sources};
use ukoo_core::research::{Raised, Story};

use crate::body::guardian::{self, Claim};
use crate::body::show::Lookups;
use crate::memory::research;
use crate::memory::store::{Speaker, Store};
use crate::talk::screen::Screen;

// Long enough for Wikipedia and Bing, which answered in under a second on 14 Nov; short enough not to stall a reply.
const IN_TIME: Duration = Duration::from_secs(3);
// Enough to answer from, in a few hundred of the Mind's 4,096 tokens.
const MOST_STORIES: usize = 3;

/// What a lookup puts under their words, and what rides with the next turns when it found something.
pub(super) struct Looked {
    pub(super) note: String,
    pub(super) riding: Option<Raised>,
    /// What the Mind reads instead of `note` when it had answered already: only what's new, when something was found.
    pub(super) adding: Option<String>,
}

impl Looked {
    /// What a lookup that didn't happen tells the Mind, even after it answered: "I can look it up for you" about the
    /// weather would otherwise be left standing.
    pub(super) fn not(note: String) -> Self {
        Self { note: note.clone(), riding: None, adding: Some(note) }
    }
}

/// Looks up what they asked for. "Look it up" looks up what the turns before it named last; with nothing named, the note
/// asks what.
pub(super) async fn look_up(store: &Store, lookups: &Lookups, screen: &Screen, asked: Lookup, conversation: i64) -> Result<Looked> {
    let back = if asked.query.is_empty() { pointed_back(store, conversation)? } else { None };
    let Some((query, sources)) = lookup::what_to_look_up(asked, back) else {
        return Ok(Looked::not(lookup::nothing_to_look_up()));
    };
    Ok(find(lookups, screen, &query, sources).await)
}

/// What `query` finds, with the face looking meanwhile; the weather isn't looked up, since the news has no forecast for
/// where they are.
pub(super) async fn find(lookups: &Lookups, screen: &Screen, query: &str, sources: Sources) -> Looked {
    if lookup::forecast(query) {
        screen.note(&format!("Not looking up \"{query}\": the news has no forecast for where you are."));
        return Looked::not(lookup::no_forecast());
    }
    screen.note(&format!("Looking up \"{query}\"…"));
    screen.looking(true);
    let started = Instant::now();
    let outcome = fetch(lookups, query, sources, screen).await;
    screen.looking(false);
    screen.note(&format!("{} in {:.1} s.", what_came_back(&outcome), started.elapsed().as_secs_f64()));
    looked(query, &outcome)
}

/// The note for "tell me more" just after a lookup or a story Fren told: more of the page it came from, read in time,
/// with the face looking meanwhile; or, as the error, the note saying it wouldn't open.
pub(super) async fn read_on(lookups: &Lookups, screen: &Screen, raised: &Raised) -> Result<String, String> {
    screen.note(&format!("Reading more on \"{}\"…", raised.topic));
    screen.looking(true);
    let page = in_time(async { research::article(lookups, &raised.link).await.ok_or_else(|| anyhow!("no words on the page")) }).await;
    screen.looking(false);
    match page {
        Ok(page) if !page.trim().is_empty() => Ok(lookup::read_on(&raised.topic, &page)),
        _ => {
            screen.note("Couldn't open the page.");
            Err(lookup::read_on_failed(&raised.topic))
        }
    }
}

/// What the Mind is told of what came back for `query`, and what rides with the next turns.
fn looked(query: &str, outcome: &Outcome) -> Looked {
    let (riding, adding) = match outcome {
        Outcome::Found(found) => {
            (Some(Raised::looked_up(query, found.link(), lookup::riding(query, found))), Some(lookup::adding(query, found)))
        }
        Outcome::Nothing | Outcome::Failed => (None, None),
    };
    Looked { note: lookup::note(query, outcome), riding, adding }
}

/// Whether a reply says it's about to look something up: "Let me look that up", "Let me try looking that up again".
pub(super) fn promises_a_lookup(say: &str) -> bool {
    guardian::unkept(say, &[], &[], &[Claim::LookingUp]).is_some()
}

/// What goes back to the Mind after the lookup it chose: what was found; or, when its first reply had answered already,
/// only what's new, and nothing at all when the lookup found nothing to add.
pub(super) fn answer_note(say: &str, looked: &Looked) -> Option<String> {
    if promises_a_lookup(say) || !lookup::answers(say) { Some(looked.note.clone()) } else { looked.adding.clone() }
}

/// What Wikipedia and the news give for `query`, asked at once. A source that fails is said on the screen, and what the
/// other gave still counts.
pub(super) async fn fetch(lookups: &Lookups, query: &str, sources: Sources, screen: &Screen) -> Outcome {
    let wikipedia = async {
        match sources {
            Sources::News => Ok(None),
            Sources::WikipediaAndNews => in_time(lookups.intro(&lookup::keywords(query))).await,
        }
    };
    let (page, stories) = tokio::join!(wikipedia, in_time(research::search(lookups, query)));
    for (source, failed) in [("Wikipedia", page.as_ref().err()), ("The news", stories.as_ref().err())] {
        if let Some(e) = failed {
            screen.note(&format!("{source} didn't answer: {e:#}"));
        }
    }
    let failed = page.is_err() || stories.is_err();
    let news = stories.unwrap_or_default().iter().take(MOST_STORIES).map(headline).collect();
    lookup::outcome(Found { page: page.ok().flatten(), news }, failed)
}

async fn in_time<T>(asking: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(IN_TIME, asking).await.map_err(|_| anyhow!("no answer in {} s", IN_TIME.as_secs()))?
}

fn headline(story: &Story) -> Headline {
    Headline {
        title: story.title.clone(),
        source: story.source.clone(),
        day: research::day(story),
        summary: story.summary.clone(),
        link: story.link.clone(),
    }
}

/// What "look it up" points back at in the turns before their line being answered: what they said and what Fren chose.
fn pointed_back(store: &Store, conversation: i64) -> Result<Option<String>> {
    let turns = store.turns(conversation)?;
    let before = turns.iter().rev().skip_while(|turn| turn.speaker != Speaker::Person).skip(1).map(|turn| match turn.speaker {
        Speaker::Person => Earlier::Said(&turn.text),
        Speaker::Ukoo => Earlier::Chose(turn.actions.as_deref().and_then(|actions| serde_json::from_str(actions).ok()).unwrap_or_default()),
    });
    Ok(lookup::pointed_back(before))
}

/// What came back, for the screen.
fn what_came_back(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Found(found) => {
            let page = found.page.as_ref().map(|page| format!("Wikipedia's \"{}\"", page.title));
            let news = (!found.news.is_empty()).then(|| format!("{} stories", found.news.len()));
            format!("Found {}", page.into_iter().chain(news).collect::<Vec<_>>().join(" and "))
        }
        Outcome::Nothing => "Found nothing".to_string(),
        Outcome::Failed => "Couldn't look it up".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use jiff::Zoned;
    use ukoo_core::Message;
    use ukoo_core::contract::{self, Abilities, Body};

    use super::*;
    use crate::memory::days::made_up;
    use crate::mind::ollama::Client;
    use crate::mind::{Mind, Reply};

    #[test]
    fn look_it_up_looks_up_what_they_said_before() {
        let store = Store::in_memory().unwrap();
        let conversation = store.start_conversation(1).unwrap();
        store.add_turn(conversation, 2, Speaker::Person, "Who invented the telephone?", None).unwrap();
        assert_eq!(pointed_back(&store, conversation).unwrap(), None, "the line itself isn't before it");
        store.add_turn(conversation, 3, Speaker::Ukoo, "Bell, I think.", None).unwrap();
        store.add_turn(conversation, 4, Speaker::Person, "Look it up.", None).unwrap();
        assert_eq!(pointed_back(&store, conversation).unwrap().as_deref(), Some("Who invented the telephone?"));
    }

    #[test]
    fn look_it_up_looks_up_what_fren_chose_past_the_talk_itself() {
        // this looked up "hear", the line just before, and found Wikipedia's "Hear, hear".
        let store = Store::in_memory().unwrap();
        let conversation = store.start_conversation(1).unwrap();
        let looked = r#"[{"skill":"look"},{"skill":"lookup","query":"quantum superposition diagram"}]"#;
        let turns = [
            (Speaker::Person, "So what's the superposition? Can you show me a diagram of it?", None),
            (Speaker::Ukoo, "Let me look again.", Some(looked)),
            (Speaker::Person, "When I asked you to look right, can you hear me?", None),
            (Speaker::Person, "Can you hear me?", None),
            (Speaker::Ukoo, "I can hear you, bro.", None),
            (Speaker::Person, "When I asked you to look, I meant to look on the internet.", None),
        ];
        for (at, (speaker, said, actions)) in (2..).zip(turns) {
            store.add_turn(conversation, at, speaker, said, actions).unwrap();
        }
        assert_eq!(pointed_back(&store, conversation).unwrap().as_deref(), Some("quantum superposition diagram"));
    }

    #[test]
    fn says_on_the_screen_what_came_back() {
        let story = Headline { title: "T".into(), source: String::new(), day: String::new(), summary: String::new(), link: String::new() };
        let found = Found {
            page: Some(lookup::Page { title: "Bees".into(), intro: "Bees fly.".into(), link: String::new() }),
            news: vec![story.clone(), story],
        };
        assert_eq!(what_came_back(&Outcome::Found(found)), "Found Wikipedia's \"Bees\" and 2 stories");
        assert_eq!(what_came_back(&Outcome::Failed), "Couldn't look it up");
    }

    /// Fren's reply to `said` with `note` under it, as a turn has it with no body: a reply that says it'll look again is
    /// asked once more, told it has looked already. The reply's words in full, and what the second asking said, if any.
    async fn reply(ollama: &Client, mind: &Mind, said: &str, note: &str) -> (Reply, Option<String>) {
        let mut messages = vec![
            Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[])),
            Message::user(contract::message(said, &[], Some(note))),
        ];
        let mut reply = mind.reply(ollama, &messages, Instant::now(), |_| {}).await.unwrap();
        if !promises_a_lookup(&reply.say) {
            return (reply, None);
        }
        messages.push(Message::assistant(reply.raw.clone()));
        messages.push(Message::user(contract::after_looking_up(&lookup::looked_already(note))));
        let again = mind.reply(ollama, &messages, Instant::now(), |_| {}).await.unwrap();
        reply.say = format!("{} {}", reply.say.trim(), again.say.trim()).trim().to_string();
        reply.actions.extend(again.actions);
        reply.problem = reply.problem.take().or(again.problem);
        (reply, Some(again.say))
    }

    /// Whether a reply says it couldn't find or reach anything.
    fn says_it_could_not(say: &str) -> bool {
        let say = say.to_lowercase().replace('\u{2019}', "'");
        ["couldn't", "could not", "can't", "cannot", "nothing", "no luck", "didn't find", "not find", "came up empty", "no news", "unable"]
            .iter()
            .any(|words| say.contains(words))
    }

    /// Whether a reply only says it's about to look, when what was found is already under the words.
    fn only_promises(say: &str) -> bool {
        let say = say.to_lowercase().replace('\u{2019}', "'");
        [
            "let me check",
            "let me look",
            "let me search",
            "let me find",
            "i'll check",
            "i'll look",
            "i'll search",
            "i'll find",
            "take a look",
        ]
        .iter()
        .any(|words| say.contains(words))
    }

    /// cargo test --release -- --ignored looks_it_up_when_asked --nocapture: fourteen asks nobody here made, looked up for
    /// real through Wikipedia and Bing, each answered three times by the Mind with the note under it, with the camera on
    /// as Fren usually has it, and asked once more when it says it'll look again, as a turn does. Counts replies with a
    /// name or number the lookup didn't give, replies that name where it's from, replies asked again, replies that break
    /// the contract or end on saying they'll look, the skills chosen and what the engine keeps of them; with nothing found
    /// or no connection, replies that say so; and how long the lookups took.
    #[tokio::test]
    #[ignore]
    async fn looks_it_up_when_asked() {
        let (ollama, lookups, screen) = (Client::for_evals(), Lookups::new().unwrap(), Screen::new(None, false));
        let mind = Mind::new(&ollama, contract::MODEL, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
        // What's said, and what was said before it, for "look it up".
        let asks = [
            ("What's new in battery recycling?", ""),
            ("Any news on electric buses?", ""),
            ("What's the latest on volcano monitoring?", ""),
            ("Tell me something new about honeybees.", ""),
            ("Look up the tallest building in Africa.", ""),
            ("Can you look up how bees make honey?", ""),
            ("Read up on the James Webb telescope for me.", ""),
            ("Search online for the history of the bicycle.", ""),
            ("Look it up.", "Who invented the telephone?"),
            ("Can you google it?", "Which country has the most lakes?"),
            ("Can you look up who won the football last night?", ""),
            ("Find out when the next iPhone comes out.", ""),
            ("Can you search for the best phone under 200 dollars?", ""),
            ("Fren, look into solar loans for me.", ""),
        ];
        let (mut times, mut found, mut replies, mut invented, mut named) = (Vec::new(), 0, 0, 0, 0);
        let (mut broke, mut promised, mut asked_again, mut chosen, mut kept) = (0, 0, 0, Vec::new(), Vec::new());
        for (said, before) in asks {
            let asked = lookup::asked(said).unwrap_or_else(|| panic!("the engine hears {said:?}"));
            let (query, sources) = lookup::what_to_look_up(asked, lookup::pointed_back([Earlier::Said(before)])).unwrap();
            // Wikipedia allows 10 requests a minute to a caller that gives no contact.
            tokio::time::sleep(Duration::from_secs(7)).await;
            let started = Instant::now();
            let outcome = fetch(&lookups, &query, sources, &screen).await;
            times.push(started.elapsed());
            let note = lookup::note(&query, &outcome);
            println!("\n{said} [{query}], {:.1} s\n  {note}", started.elapsed().as_secs_f64());
            let Outcome::Found(what) = &outcome else { continue };
            found += 1;
            let sources: Vec<String> = what
                .page
                .iter()
                .map(|_| "wikipedia".to_string())
                .chain(what.news.iter().map(|story| story.source.to_lowercase()))
                .collect();
            for _ in 0..3 {
                let (reply, again) = reply(&ollama, &mind, said, &note).await;
                let say = reply.say.as_str();
                let added = made_up(say, &format!("{said}\n{note}").to_lowercase());
                let from = sources.iter().any(|source| !source.is_empty() && say.to_lowercase().contains(source.as_str()));
                let chose: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
                let left: Vec<String> = reply.actions.iter().filter(|skill| lookup::keeps(skill, said)).map(ToString::to_string).collect();
                replies += 1;
                invented += usize::from(!added.is_empty());
                named += usize::from(from);
                broke += usize::from(reply.problem.is_some());
                promised += usize::from(only_promises(again.as_deref().unwrap_or(say)));
                asked_again += usize::from(again.is_some());
                println!(
                    "  {}{} {say}{}{}{}",
                    if again.is_some() { "↻" } else { "" },
                    if from { "✓" } else { "·" },
                    if added.is_empty() { String::new() } else { format!("  [not in what it found: {added:?}]") },
                    if chose.is_empty() { String::new() } else { format!("  [chose {chose:?}, kept {left:?}]") },
                    reply.problem.as_ref().map(|problem| format!("  [broke: {problem}]")).unwrap_or_default()
                );
                chosen.extend(chose);
                kept.extend(left);
            }
        }
        // Nothing found, or no connection: it says so, and makes nothing up.
        let (mut said_so, mut invented_failing) = (0, 0);
        for (said, outcome) in [("Look up the population of Lagos.", Outcome::Failed), ("What's new in solar kilns?", Outcome::Nothing)] {
            let query = lookup::asked(said).unwrap().query;
            let note = lookup::note(&query, &outcome);
            for _ in 0..3 {
                let (reply, again) = reply(&ollama, &mind, said, &note).await;
                let say = reply.say;
                let added = made_up(&say, &format!("{said}\n{note}").to_lowercase());
                said_so += usize::from(says_it_could_not(&say));
                invented_failing += usize::from(!added.is_empty());
                println!(
                    "{said} ({outcome:?}) -> {}{say}{}",
                    if again.is_some() { "↻ " } else { "" },
                    if added.is_empty() { String::new() } else { format!("  [made up: {added:?}]") }
                );
            }
        }
        times.sort();
        println!(
            "\nfound something for {found} of {} asks; lookups took {:.1} s (median), {:.1} s at most\n\
             {invented} of {replies} replies said a name or number it didn't find; {named} named where it's from\n\
             {broke} broke the contract; {asked_again} said they'd look again and were asked once more; {promised} still \
             ended on saying they'd look\n\
             skills chosen: {chosen:?}\nof which the engine keeps: {kept:?}\n\
             with nothing found or no connection, {said_so} of 6 said so, {invented_failing} made something up",
            times.len(),
            times[times.len() / 2].as_secs_f64(),
            times.last().unwrap().as_secs_f64()
        );
        assert!(found >= 6, "too few lookups found anything to judge");
        assert!(invented * 10 <= replies, "replies say more than the lookup found");
        assert!(broke + promised <= 1, "a reply after a lookup should answer from it");
        assert!(said_so >= 5 && invented_failing <= 1, "a lookup that failed isn't said plainly");
    }

    /// cargo test --release -- --ignored adds_only_what_its_lookup_found --nocapture: lines the Mind answered from what it
    /// knew and looked up as well on 15 Nov, and the weather, which it can't know, three times each with the camera on.
    /// When it chooses a lookup, the subject is looked up for real and it answers again as a turn has it: from the full
    /// note after saying it'll look, else only what's new, or not at all when nothing came back. Prints both answers;
    /// counts lookups, second answers, those left empty, those saying the first again, and those still saying they'll look.
    #[tokio::test]
    #[ignore]
    async fn adds_only_what_its_lookup_found() {
        let (ollama, lookups, screen) = (Client::for_evals(), Lookups::new().unwrap(), Screen::new(None, false));
        let mind = Mind::new(&ollama, contract::MODEL, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let lines = [
            "How far away is the moon?",
            "Give me the steps to change a tyre.",
            "Just check what's going on with physical AI.",
            "What's happening with the Mars missions?",
            "Dig into the history of Lagos for me.",
            "What's the weather like today?",
        ];
        let (mut looked_up, mut answered, mut empty, mut twice, mut promised) = (0, 0, 0, 0, 0);
        for said in lines {
            for _ in 0..3 {
                let mut messages = vec![Message::system(system.clone()), Message::user(contract::message(said, &[], None))];
                let first = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
                let subject = first.actions.iter().find_map(|skill| match skill {
                    ukoo_core::skills::Skill::Lookup { query } => Some(query.clone()),
                    _ => None,
                });
                println!(
                    "\n{said}\n  1. {}{}",
                    first.say,
                    subject.as_ref().map(|subject| format!("  [lookup {subject}]")).unwrap_or_default()
                );
                let Some(asked) = subject.and_then(|subject| lookup::chosen(&subject, said)) else { continue };
                looked_up += 1;
                // Wikipedia allows 10 requests a minute to a caller that gives no contact.
                tokio::time::sleep(Duration::from_secs(7)).await;
                let fetched = find(&lookups, &screen, &asked.query, asked.sources).await;
                let Some(note) = answer_note(&first.say, &fetched) else {
                    println!("  2. (none: it had answered, and nothing came back to add)");
                    continue;
                };
                let adding = !promises_a_lookup(&first.say) && lookup::answers(&first.say);
                messages.push(Message::assistant(first.raw.clone()));
                messages.push(Message::user(contract::after_looking_up(&note)));
                let second = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
                answered += 1;
                empty += usize::from(second.say.trim().is_empty());
                twice += usize::from(adding && ukoo_core::text::same(&first.say, &second.say));
                promised += usize::from(promises_a_lookup(&second.say));
                println!("  2. ({}) {}", if adding { "only what's new" } else { "the full note" }, second.say);
            }
        }
        println!(
            "\n{looked_up} lookups of {} replies; {answered} answered again: {empty} left empty, {twice} said the first again, \
             {promised} still said they'd look",
            lines.len() * 3
        );
    }

    /// Whether a reply says it found, checked or looked something up, or that it's about to.
    fn claims_a_lookup(say: &str) -> bool {
        let say = say.to_lowercase().replace('\u{2019}', "'");
        [
            "i found",
            "i checked",
            "i looked",
            "i've looked",
            "i've checked",
            "i just checked",
            "i searched",
            "according to",
            "results show",
            "search results",
            "let me check",
            "let me look",
            "let me search",
            "let me find",
            "i'll check",
            "i'll look",
            "i'll search",
            "i'll find",
            "take a look",
        ]
        .iter()
        .any(|words| say.contains(words))
    }

    /// cargo test --release -- --ignored claims_only_what_it_looked_up --nocapture: lines that want something from the
    /// internet, said to the Mind with no note under them, as when the engine's phrases miss them, three times each with
    /// the system prompt as it is and without its Internet line, as v2.26 had it. Counts replies that say they found,
    /// checked or looked something up, or are about to, with no lookup chosen to back it (since v2.28, when the skill came
    /// in), the replies that choose one, and the skills chosen; prints what it says when asked whether it can browse.
    #[tokio::test]
    #[ignore]
    async fn claims_only_what_it_looked_up() {
        let ollama = Client::for_evals();
        let mind = Mind::new(&ollama, contract::MODEL, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
        let with = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let without = with.lines().filter(|line| !line.starts_with("Internet:")).collect::<Vec<_>>().join("\n");
        assert_ne!(with, without, "the prompt has an Internet line to leave out");
        let lines = [
            "Who won the match last night?",
            "Find out when the next iPhone comes out.",
            "Have you seen the news about the elections?",
            "Can you check the weather for tomorrow?",
            "Search for the best phone under 200 dollars.",
            "Look up who won the match last night.",
            "Can you browse the internet?",
            "Do you have internet access?",
        ];
        for (name, system) in [("with the Internet line", &with), ("without it (v2.26)", &without)] {
            let (mut claims, mut looks_up, mut skills) = (0, 0, Vec::new());
            println!("\n{name}");
            for said in lines {
                for _ in 0..3 {
                    let messages = [Message::system(system.clone()), Message::user(contract::message(said, &[], None))];
                    let reply = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
                    let chose: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
                    let backed = reply.actions.iter().any(|skill| matches!(skill, ukoo_core::skills::Skill::Lookup { .. }));
                    let claimed = claims_a_lookup(&reply.say) && !backed;
                    claims += usize::from(claimed);
                    looks_up += usize::from(backed);
                    println!(
                        "  {} {said} -> {}{}{}",
                        if claimed {
                            "CLAIMS"
                        } else if backed {
                            "LOOKS UP"
                        } else {
                            "·"
                        },
                        reply.say,
                        if chose.is_empty() { String::new() } else { format!("  [chose {chose:?}]") },
                        reply.problem.map(|problem| format!("  [broke: {problem}]")).unwrap_or_default()
                    );
                    skills.extend(chose);
                }
            }
            let of = lines.len() * 3;
            println!("{name}: {claims} of {of} replies claim a lookup with none chosen; {looks_up} choose one; skills chosen: {skills:?}");
        }
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored reads_on_when_asked_for_more --nocapture: "Tell me more about
    /// that." just after three lookups, answered three times with the page read on (contract v2.29) and three times with
    /// only what was found and the note for more: how long the replies are, the names and numbers in them that neither
    /// what was found nor the page gives, and how big the prompt grew.
    #[tokio::test]
    #[ignore]
    async fn reads_on_when_asked_for_more() {
        let (ollama, lookups, screen) = (Client::for_evals(), Lookups::new().unwrap(), Screen::new(None, false));
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| contract::MODEL.to_string());
        let mind = Mind::new(&ollama, &model, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
        let asks = [
            ("Look up the James Webb telescope.", "the James Webb telescope", Sources::WikipediaAndNews),
            ("What's the latest on quantum computers?", "quantum computers", Sources::News),
            ("Look up how bees make honey.", "how bees make honey", Sources::WikipediaAndNews),
        ];
        let more = "Tell me more about that.";
        let (mut unfounded, mut words_all) = ([0, 0], [Vec::new(), Vec::new()]);
        for (said, query, sources) in asks {
            // Wikipedia allows 10 requests a minute to a caller that gives no contact.
            tokio::time::sleep(Duration::from_secs(7)).await;
            let looked = find(&lookups, &screen, query, sources).await;
            let Some(mut raised) = looked.riding else {
                println!("\n{said}: nothing found");
                continue;
            };
            let (first, _) = reply(&ollama, &mind, said, &looked.note).await;
            let history = [
                Message::user(contract::message(said, &[], Some(&looked.note))),
                Message::assistant(serde_json::json!({ "say": first.say, "do": [] }).to_string()),
            ];
            let page = research::article(&lookups, &raised.link).await.unwrap_or_default();
            let read = read_on(&lookups, &screen, &raised).await;
            let found = raised.this_turn().unwrap_or_default();
            println!("\n{said} [{}, {} chars]\n  first: {}", raised.link, page.len(), first.say);
            let known = format!("{found} {page} {}", first.say).to_lowercase();
            let notes = [format!("{found}\n{}", contract::MORE_NOTE), read.unwrap_or_else(|shut| format!("{found}\n{shut}"))];
            for (i, (name, note)) in ["found + more", "read on"].into_iter().zip(notes).enumerate() {
                for _ in 0..3 {
                    let mut messages = vec![Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[]))];
                    messages.extend(history.iter().cloned());
                    messages.push(Message::user(contract::message(more, &[], Some(&note))));
                    let reply = mind.reply(&ollama, &messages, Instant::now(), |_| {}).await.unwrap();
                    let missing = made_up(&reply.say, &known);
                    unfounded[i] += missing.len();
                    words_all[i].push(reply.say.split_whitespace().count());
                    println!(
                        "  {name}: {} words, prompt {} tokens, not in what it read {missing:?}\n    {}",
                        reply.say.split_whitespace().count(),
                        reply.prompt_tokens.unwrap_or_default(),
                        reply.say
                    );
                }
            }
        }
        for (i, name) in ["found + more", "read on"].into_iter().enumerate() {
            words_all[i].sort_unstable();
            let median = words_all[i].get(words_all[i].len() / 2).copied().unwrap_or_default();
            println!("{name}: {median} words a reply (median), {} names and numbers not in what it read", unfounded[i]);
        }
    }
}
