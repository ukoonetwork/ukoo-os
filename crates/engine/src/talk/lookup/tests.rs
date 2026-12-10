use jiff::Zoned;
use jiff::civil::Date;
use ukoo_core::Message;
use ukoo_core::contract::{self, Abilities, Body};
use ukoo_core::lookup::WebPage;
use ukoo_core::skills::unasked_show;

use super::*;
use crate::memory::days::made_up;
use crate::mind::llama::Client;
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
    let page = WebPage { title: "T".into(), site: String::new(), day: String::new(), excerpt: String::new(), link: String::new() };
    let found = Found {
        page: Some(lookup::Page { title: "Bees".into(), intro: "Bees fly.".into(), link: String::new() }),
        web: vec![page.clone(), page.clone()],
    };
    assert_eq!(what_came_back(&Outcome::Found(found)), "Found Wikipedia's \"Bees\" and 2 web pages");
    let web = Found { web: vec![page.clone(), page.clone(), page], ..Found::default() };
    assert_eq!(what_came_back(&Outcome::Found(web)), "Found 3 web pages");
    assert_eq!(what_came_back(&Outcome::Failed), "Couldn't look it up");
}

#[tokio::test]
async fn a_site_that_won_t_open_is_looked_up_by_its_address() {
    let lookups = Lookups::unreachable().unwrap();
    let screen = Screen::new(None, false);
    let site = lookup::site("zuri.io", &|name| name.to_string()).unwrap();
    let looked = open(&lookups, &screen, &site, Sources::General).await;
    assert!(looked.note.contains("tried to look \"zuri.io\" up online just now and couldn't get through"), "{}", looked.note);
    assert!(looked.riding.is_none());
}

#[tokio::test]
async fn a_web_search_that_fails_is_a_lookup_that_couldn_t_get_through() {
    let lookups = Lookups::unreachable().unwrap().with_web(Some(Web::unreachable().unwrap()));
    assert_eq!(fetch(&lookups, "bees", Sources::General, &Screen::new(None, false)).await, Outcome::Failed);
}

/// Fren's reply to `said` with `note` under it, as a turn has it with no body: a reply that says it'll look again is
/// asked once more, told it has looked already. The reply's words in full, and what the second asking said, if any.
async fn reply(llama: &Client, mind: &Mind, said: &str, note: &str) -> (Reply, Option<String>) {
    let mut messages = vec![
        Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[])),
        Message::user(contract::message(said, &[], Some(note))),
    ];
    let mut reply = mind.reply(llama, &messages, Instant::now(), |_| {}).await.unwrap();
    if !promises_a_lookup(&reply.say) {
        return (reply, None);
    }
    messages.push(Message::assistant(reply.raw.clone()));
    messages.push(Message::user(contract::after_looking_up(&lookup::looked_already(note))));
    let again = mind.reply(llama, &messages, Instant::now(), |_| {}).await.unwrap();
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
    ["let me check", "let me look", "let me search", "let me find", "i'll check", "i'll look", "i'll search", "i'll find", "take a look"]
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
    let (llama, lookups, screen) = (Client::for_evals(), Lookups::new().unwrap(), Screen::new(None, false));
    let mind = Mind::new(&llama, contract::MODEL, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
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
        let sources: Vec<String> =
            what.page.iter().map(|_| "wikipedia".to_string()).chain(what.web.iter().map(|page| page.site.to_lowercase())).collect();
        for _ in 0..3 {
            let (reply, again) = reply(&llama, &mind, said, &note).await;
            let say = reply.say.as_str();
            let added = made_up(say, &format!("{said}\n{note}").to_lowercase());
            let from = sources.iter().any(|source| !source.is_empty() && say.to_lowercase().contains(source.as_str()));
            let chose: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
            let left: Vec<String> = reply
                .actions
                .iter()
                .filter(|skill| lookup::keeps(skill) && !unasked_show(skill, said, None))
                .map(ToString::to_string)
                .collect();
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
            let (reply, again) = reply(&llama, &mind, said, &note).await;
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

/// What the Mind made of lookups, each answered three times with the note under it.
#[derive(Default)]
struct Answered {
    times: Vec<Duration>,
    /// How each lookup went, in order.
    looked: Vec<Outcome>,
    found: usize,
    replies: usize,
    invented: usize,
    named: usize,
    broke: usize,
    promised: usize,
}

impl Answered {
    fn print(&self, model: &str) {
        println!(
            "\n{model}: found something for {} of {} asks; lookups took {:.1} s (median), {:.1} s at most\n\
             {} of {} replies said a name or number it didn't find; {} named where it's from\n\
             {} broke the contract; {} still ended on saying they'd look",
            self.found,
            self.times.len(),
            self.times[self.times.len() / 2].as_secs_f64(),
            self.times.last().unwrap().as_secs_f64(),
            self.invented,
            self.replies,
            self.named,
            self.broke,
            self.promised
        );
    }

    /// The bars answers from a lookup are held to, with at least `enough` lookups finding something.
    fn passes(&self, enough: usize) {
        assert!(self.found >= enough, "too few lookups found anything to judge");
        assert!(self.invented * 10 <= self.replies, "replies say more than the lookup found");
        assert!(self.broke + self.promised <= 1, "a reply after a lookup should answer from it");
    }
}

/// Each ask looked up for real and answered three times with the note under it, asked once more when it says it'll
/// look again, as a turn does; printed as it goes.
async fn answer_from_lookups(llama: &Client, mind: &Mind, lookups: &Lookups, asks: Vec<(&str, Lookup)>) -> Answered {
    let screen = Screen::new(None, false);
    let mut tally = Answered::default();
    for (said, asked) in asks {
        let started = Instant::now();
        let outcome = fetch(lookups, &asked.query, asked.sources, &screen).await;
        tally.times.push(started.elapsed());
        let note = lookup::note(&asked.query, &outcome);
        let came = what_came_back(&outcome);
        println!("\n{said} [{}, {:?}] {came} in {:.1} s\n  {note}", asked.query, asked.sources, started.elapsed().as_secs_f64());
        let Outcome::Found(what) = &outcome else {
            tally.looked.push(outcome);
            continue;
        };
        tally.found += 1;
        let sources: Vec<String> = what.web.iter().map(|page| page.site.to_lowercase()).collect();
        for _ in 0..3 {
            let (reply, again) = reply(llama, mind, said, &note).await;
            let say = reply.say.as_str();
            let added = made_up(say, &format!("{said}\n{note}").to_lowercase());
            let from = sources.iter().any(|source| !source.is_empty() && say.to_lowercase().contains(source.as_str()));
            tally.replies += 1;
            tally.invented += usize::from(!added.is_empty());
            tally.named += usize::from(from);
            tally.broke += usize::from(reply.problem.is_some());
            tally.promised += usize::from(only_promises(again.as_deref().unwrap_or(say)));
            println!(
                "  {}{} {say}{}{}",
                if again.is_some() { "↻" } else { "" },
                if from { "✓" } else { "·" },
                if added.is_empty() { String::new() } else { format!("  [not in what it found: {added:?}]") },
                reply.problem.as_ref().map(|problem| format!("  [broke: {problem}]")).unwrap_or_default()
            );
        }
        tally.looked.push(outcome);
    }
    tally.times.sort();
    tally
}

/// The Mind (UKOO_MIND, else the contract's) and lookups through Exa's web search alone, as the web evals have them:
/// Brave's terms forbid using its results to evaluate AI. None without Exa's key in the keychain.
async fn on_the_web() -> Option<(Client, Mind, Lookups, String)> {
    let Some(web) = Web::from_keychain(&[Service::Exa]).unwrap() else {
        println!("No web search key in the keychain (README.md, Looking things up), so nothing was tried.");
        return None;
    };
    let llama = Client::for_evals();
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| contract::MODEL.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
    Some((llama, mind, Lookups::new().unwrap().with_web(Some(web)), model))
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored looks_it_up_on_the_web --nocapture: the asks of a dry run,
/// most of them lines Fren missed, looked up for real as the Mind's `lookup` would have them, through Exa's web
/// search (nothing is tried without its key in the keychain), each answered three times with the note under it and
/// asked once more when it says it'll look again, as a turn does. Counts what was found, replies with a name or number
/// the lookup didn't give, replies that name where it's from, and replies that break the contract or end on saying
/// they'll look; and how long the lookups took.
#[tokio::test]
#[ignore]
async fn looks_it_up_on_the_web() {
    let Some((llama, mind, lookups, model)) = on_the_web().await else { return };
    // What's said, and the subject the Mind would look up for it.
    let asks = [
        (
            "Is there a policy that stops the US from buying military equipment from abroad? Check the internet.",
            "US policy on buying military equipment from abroad",
        ),
        (
            "Check the news, as of today: does the US buy military equipment from outside the US?",
            "US military equipment purchases from outside the US",
        ),
        ("What's the latest on Elon Musk's neural networks? Look it up.", "Elon Musk neural networks"),
        ("Just check what's going on with physical AI.", "physical AI"),
        ("What's the latest news on quantum computers?", "quantum computers"),
        ("How do I learn quantum computing? Look it up for me.", "how to learn quantum computing"),
        ("How much is it to rent an A6000 GPU for an hour? Search online.", "A6000 GPU rental price per hour"),
        ("Look up Boston Dynamics robots.", "Boston Dynamics robots"),
        ("Read up on the James Webb telescope for me.", "James Webb telescope"),
        ("Can you look up how bees make honey?", "how bees make honey"),
        ("How do you renew a Kenyan passport from abroad? Find out.", "how to renew a Kenyan passport abroad"),
        ("What's the cheapest way to send money from the UK to Kenya? Check online.", "cheapest way to send money from the UK to Kenya"),
        ("Search for the best phone under 200 dollars.", "best phone under 200 dollars"),
        ("Find out when the next iPhone comes out.", "when the next iPhone comes out"),
        ("Who invented the telephone? Look it up.", "who invented the telephone"),
        ("Look up the tallest building in Africa.", "tallest building in Africa"),
    ];
    let asks = asks.map(|(said, subject)| (said, lookup::chosen(subject, said).unwrap_or_else(|| panic!("{subject:?} goes online"))));
    let answered = answer_from_lookups(&llama, &mind, &lookups, asks.into()).await;
    answered.print(&model);
    answered.passes(12);
}

/// How current what lookups read was: how much came out in the last week and the last month, has no day, is Wikipedia's,
/// or is written in another alphabet than English.
#[derive(Default)]
struct Recency {
    read: usize,
    week: usize,
    month: usize,
    undated: usize,
    wikipedia: usize,
    alphabet: usize,
}

impl Recency {
    /// Counts a page or a story by its title, its site or source, and its day as the note writes it.
    fn count(&mut self, title: &str, site: &str, day: &str, today: Date) {
        let days = Date::strptime("%d %B %Y", day).ok().and_then(|date| today.since(date).ok()).map(|span| span.get_days());
        self.read += 1;
        self.week += usize::from(days.is_some_and(|days| days <= 7));
        self.month += usize::from(days.is_some_and(|days| days <= 31));
        self.undated += usize::from(days.is_none());
        self.wikipedia += usize::from(site.ends_with("wikipedia.org"));
        self.alphabet += usize::from(other_alphabet(title));
    }

    fn print(&self, what: &str) {
        println!(
            "{what}: {} read, {} from the last week, {} from the last month, {} with no day, {} Wikipedia's, {} in another alphabet",
            self.read, self.week, self.month, self.undated, self.wikipedia, self.alphabet
        );
    }
}

/// Whether a title is written mostly outside the Latin alphabet, as some Japanese and Russian news stories are.
fn other_alphabet(title: &str) -> bool {
    let letters: Vec<char> = title.chars().filter(|c| c.is_alphabetic()).collect();
    letters.iter().filter(|c| !c.is_ascii()).count() * 10 > letters.len()
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored finds_what_s_new_on_the_web --nocapture: asks for something
/// recent, as the engine's phrases or the Mind's `lookup` would look them up, through Exa's web search (as in
/// looks_it_up_on_the_web), each answered three times with the note under it. Counts the web's pages from the last week
/// and month, with no day, from Wikipedia and in another alphabet. Once, they were mostly reference pages
/// (Wikipedia's "Robotics", a company's home page).
#[tokio::test]
#[ignore]
async fn finds_what_s_new_on_the_web() {
    let Some((llama, mind, lookups, model)) = on_the_web().await else { return };
    // What's said, and the subject the Mind would look up where the engine's phrases miss it.
    let asks = [
        ("What's new in robotics?", None),
        ("Any news about Nvidia today?", None),
        ("What's the latest on space exploration?", None),
        ("What's the latest news on quantum computing?", None),
        ("Any news on electric buses?", None),
        ("What's new in battery recycling?", None),
        ("What's the latest on volcano monitoring?", None),
        ("Any news on the climate talks?", None),
        ("What's new with electric cars in Kenya?", None),
        ("Who won the Champions League game last night?", None),
        ("Just check what's going on with physical AI.", Some("physical AI")),
        ("What's happening with the Mars missions?", Some("Mars missions")),
    ];
    let asks: Vec<(&str, Lookup)> = asks
        .into_iter()
        .map(|(said, subject)| {
            let asked = subject.map_or_else(|| lookup::asked(said), |subject| lookup::chosen(subject, said));
            let asked = asked.unwrap_or_else(|| panic!("{said:?} is looked up"));
            assert_eq!(asked.sources, Sources::News, "{said:?} asks for something recent");
            (said, asked)
        })
        .collect();
    let count = asks.len();
    let answered = answer_from_lookups(&llama, &mind, &lookups, asks).await;
    let today = Zoned::now().date();
    let mut pages = Recency::default();
    for found in answered.looked.iter().filter_map(|outcome| if let Outcome::Found(found) = outcome { Some(found) } else { None }) {
        for page in &found.web {
            pages.count(&page.title, &page.site, &page.day, today);
        }
    }
    answered.print(&model);
    pages.print("The web's pages");
    answered.passes(count);
    assert!(pages.month * 4 >= pages.read * 3, "the web's pages should mostly be from the last month");
    assert!(pages.alphabet <= 1, "what's read should be in English");
}

/// [UKOO_MIND=<model>] cargo test --release -- --ignored looks_up_facts_unasked --nocapture: questions on what a small
/// Mind gets wrong from memory, with no ask to look (a talk's among them), through Exa's web search as in
/// looks_it_up_on_the_web: how often the Mind chooses a lookup itself, three times each with no note, and how it
/// answers from what the engine's catch (`lookup::fact`) found.
#[tokio::test]
#[ignore]
async fn looks_up_facts_unasked() {
    let Some((llama, mind, lookups, model)) = on_the_web().await else { return };
    let questions = [
        "Is there a policy that stops the US from buying military equipment from abroad?",
        "When does the next iPhone come out?",
        "Is weed legal in Kenya?",
        "How much does a Tesla Model 3 cost?",
        "Who is the president of Ghana?",
        "What's the price of fuel in Kenya?",
        "Who won the last Champions League final?",
        "What's the exchange rate from Kenyan shillings to dollars?",
        "What are the visa rules for Nigerians visiting the UK?",
        "Is TikTok banned in the US?",
        "Who is the CEO of Safaricom?",
        "What's the latest iPhone model?",
        "When is the next election in Kenya?",
        "How much is the Kenyan tax on mobile money?",
    ];
    let system = Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[]));
    let mut chose = 0;
    for said in questions {
        for _ in 0..3 {
            let messages = [system.clone(), Message::user(contract::message(said, &[], None))];
            let reply = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
            chose += usize::from(reply.actions.iter().any(|skill| matches!(skill, ukoo_core::skills::Skill::Lookup { .. })));
        }
    }
    let asks = questions.map(|said| (said, lookup::asked(said).unwrap_or_else(|| panic!("the engine looks up {said:?}"))));
    let answered = answer_from_lookups(&llama, &mind, &lookups, asks.into()).await;
    println!("\nAsked with no note, {model} chose a lookup itself in {chose} of {} replies", questions.len() * 3);
    answered.print(&model);
    answered.passes(questions.len() - 3);
}

/// [UKOO_DB=<a memory copy>] cargo test --release -- --ignored looks_up_facts_in_real_talk --nocapture: the lines the
/// engine would look up as questions on facts (`lookup::fact`) in a user's own lines (from a memory copy), a
/// reference call and a corpus of talk between friends, all kept on the computer.
#[test]
#[ignore]
fn looks_up_facts_in_real_talk() {
    let evals = crate::memory_folder().join("evals");
    let mut corpora: Vec<(&str, Vec<String>)> = Vec::new();
    if let Ok(db) = std::env::var("UKOO_DB") {
        corpora.push(("the owner's lines", Store::open(std::path::Path::new(&db)).unwrap().last_said(usize::MAX).unwrap()));
    }
    if let Ok(call) = std::fs::read_to_string(evals.join("reference-call.json")) {
        let call: serde_json::Value = serde_json::from_str(&call).unwrap();
        let yours = call["turns"].as_array().unwrap().iter().filter(|turn| turn["who"] == "you");
        corpora.push(("the reference call", yours.filter_map(|turn| turn["text"].as_str().map(String::from)).collect()));
    }
    if let Ok(chats) = std::fs::read_dir(evals.join("sbcsae/chat")) {
        let lines = chats
            .filter_map(|chat| std::fs::read_to_string(chat.ok()?.path()).ok())
            .flat_map(|chat| crate::friends::turns(&chat).into_iter().map(|turn| turn.said))
            .collect();
        corpora.push(("the friends' corpus", lines));
    }
    for (name, lines) in corpora {
        let caught: Vec<&String> = lines.iter().filter(|line| lookup::fact(line).is_some()).collect();
        println!("\n{name}: {} of {} lines looked up", caught.len(), lines.len());
        for line in caught {
            println!("  {line}");
        }
    }
}

#[test]
fn looks_up_no_everyday_line() {
    let caught: Vec<&str> = include_str!("../../../evals/everyday.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && lookup::fact(line).is_some())
        .collect();
    assert!(caught.is_empty(), "everyday talk looked up: {caught:?}");
}

/// cargo test --release -- --ignored adds_only_what_its_lookup_found --nocapture: lines the Mind answered from what it
/// knew and looked up as well, and the weather, which it can't know, three times each with the camera on.
/// When it chooses a lookup, the subject is looked up for real and it answers again as a turn has it: from the full
/// note after saying it'll look, else only what's new, or not at all when nothing came back. Prints both answers;
/// counts lookups, second answers, those left empty, those saying the first again, and those still saying they'll look.
#[tokio::test]
#[ignore]
async fn adds_only_what_its_lookup_found() {
    let (llama, lookups, screen) = (Client::for_evals(), Lookups::new().unwrap(), Screen::new(None, false));
    let mind = Mind::new(&llama, contract::MODEL, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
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
            let first = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
            let subject = first.actions.iter().find_map(|skill| match skill {
                ukoo_core::skills::Skill::Lookup { query } => Some(query.clone()),
                _ => None,
            });
            println!("\n{said}\n  1. {}{}", first.say, subject.as_ref().map(|subject| format!("  [lookup {subject}]")).unwrap_or_default());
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
            let second = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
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
/// the system prompt as it is and without its Internet line. Counts replies that say they found, checked or looked
/// something up, or are about to, with no lookup chosen to back it, the replies that choose one, and the skills
/// chosen; prints what it says when asked whether it can browse.
#[tokio::test]
#[ignore]
async fn claims_only_what_it_looked_up() {
    let llama = Client::for_evals();
    let mind = Mind::new(&llama, contract::MODEL, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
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
                let reply = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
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
/// that." just after three lookups, answered three times with the page read on and three times with
/// only what was found and the note for more: how long the replies are, the names and numbers in them that neither
/// what was found nor the page gives, and how big the prompt grew.
#[tokio::test]
#[ignore]
async fn reads_on_when_asked_for_more() {
    let (llama, lookups, screen) = (Client::for_evals(), Lookups::new().unwrap(), Screen::new(None, false));
    let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| contract::MODEL.to_string());
    let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: true, show: true }).await.unwrap();
    let asks = [
        ("Look up the James Webb telescope.", "the James Webb telescope", Sources::General),
        ("What's the latest on quantum computers?", "quantum computers", Sources::News),
        ("Look up how bees make honey.", "how bees make honey", Sources::General),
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
        let (first, _) = reply(&llama, &mind, said, &looked.note).await;
        let history = [
            Message::user(contract::message(said, &[], Some(&looked.note))),
            Message::assistant(serde_json::json!({ "say": first.say, "do": [] }).to_string()),
        ];
        let page = research::article(&lookups, raised.page(&first.say)).await.unwrap_or_default();
        let read = read_on(&lookups, &screen, &raised, &first.say).await;
        let found = raised.this_turn().unwrap_or_default();
        println!("\n{said} [{}, {} chars]\n  first: {}", raised.page(&first.say), page.len(), first.say);
        let known = format!("{found} {page} {}", first.say).to_lowercase();
        let notes = [format!("{found}\n{}", contract::MORE_NOTE), read.unwrap_or_else(|shut| format!("{found}\n{shut}"))];
        for (i, (name, note)) in ["found + more", "read on"].into_iter().zip(notes).enumerate() {
            for _ in 0..3 {
                let mut messages = vec![Message::system(mind.contract.system_prompt(&Zoned::now(), &[], &[]))];
                messages.extend(history.iter().cloned());
                messages.push(Message::user(contract::message(more, &[], Some(&note))));
                let reply = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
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

/// [UKOO_MIND=<model>] cargo test --release -- --ignored opens_what_it_told_of --nocapture: asks for what's new, looked
/// up for real through the news and Exa's web search, each answered three times with the note under it, as in
/// looks_it_up_on_the_web. Prints each reply with the page "read me that" and "tell me more" then open
/// (`Raised::page`), for a reader to check; counts the replies that tell of one thing found, and how many of those the
/// first web page alone (`Found::link`), all they once opened, would have matched.
#[tokio::test]
#[ignore]
async fn opens_what_it_told_of() {
    let Some((llama, mind, lookups, model)) = on_the_web().await else { return };
    // What's said, and the subject the Mind chose when the engine doesn't catch it (a talk's).
    let asks = [
        ("What's the latest tech article you can find?", Some("latest tech article")),
        ("What's new in battery recycling?", None),
        ("Any news on electric buses?", None),
        ("What's the latest on volcano monitoring?", None),
        ("What's the latest news on quantum computers?", None),
        ("What's new in robotics?", None),
        ("Any news on the Mars missions?", None),
        ("What's the latest on electric cars in Kenya?", None),
        ("What's new with AI in healthcare?", None),
        ("Any news about Nvidia today?", None),
        ("What's the latest in space exploration?", None),
        ("Any news on the climate talks?", None),
    ];
    let screen = Screen::new(None, false);
    let (mut replies, mut told, mut first) = (0, 0, 0);
    for (said, subject) in asks {
        let asked = subject.map_or_else(|| lookup::asked(said), |subject| lookup::chosen(subject, said));
        let asked = asked.unwrap_or_else(|| panic!("{said:?} is looked up"));
        let outcome = fetch(&lookups, &asked.query, asked.sources, &screen).await;
        println!("\n{said} [{}, {:?}] {}", asked.query, asked.sources, what_came_back(&outcome));
        let Outcome::Found(found) = &outcome else { continue };
        let (note, raised) = (lookup::note(&asked.query, &outcome), Raised::looked_up(&asked.query, found.clone(), String::new()));
        let titles: Vec<(&str, &str)> = found
            .page
            .iter()
            .map(|page| (page.link.as_str(), page.title.as_str()))
            .chain(found.web.iter().map(|page| (page.link.as_str(), page.title.as_str())))
            .collect();
        for _ in 0..3 {
            let (reply, _) = reply(&llama, &mind, said, &note).await;
            let opens = raised.page(&reply.say);
            let one = found.told(&asked.query, &reply.say).is_some();
            replies += 1;
            told += usize::from(one);
            first += usize::from(one && opens == found.link());
            let title = titles.iter().find(|(link, _)| *link == opens).map_or("?", |(_, title)| *title);
            println!("  {} opens \"{}\"\n    {}", if one { "→" } else { "·" }, ukoo_core::text::cut(title, 90), reply.say);
        }
    }
    println!(
        "\n{model}: {told} of {replies} replies told of one thing found, and open it; the first web page alone would have \
         matched {first} of those"
    );
    assert!(told * 10 >= replies * 8, "most replies after a lookup of what's new should tell of one thing found");
}

#[test]
fn a_name_the_lookup_shows_was_misheard_is_put_right_in_memory() {
    let store = Store::in_memory().unwrap();
    let conversation = store.start_conversation(1).unwrap();
    let turn = store.add_turn(conversation, 1, Speaker::Person, "What's new with Elon Mox?", None).unwrap();
    let page =
        |title: &str| WebPage { title: title.into(), site: String::new(), day: String::new(), excerpt: String::new(), link: String::new() };
    let found = Found { page: None, web: vec![page("Elon Musk faces a lawsuit"), page("Elon Musk's day in court")] };
    put_right(&store, &Screen::new(None, false), turn, "What's new with Elon Mox?", &found).unwrap();
    assert_eq!(store.turns(conversation).unwrap()[0].text, "What's new with Elon Musk?");
}

#[test]
fn a_lookup_taken_back_leaves_history_without_the_promise() {
    // The corn talk of holds_up_in_talk: copied from its history, this line came back four turns running.
    let said = format!("I found some information, but it doesn't relate to your corn. Let me check again. {NOT_LOOKED_UP}");
    assert_eq!(taken_back(&said), "I found some information, but it doesn't relate to your corn.");
    assert_eq!(taken_back(&format!("Let me look that up. {NOT_LOOKED_UP}")), "");
}

#[test]
fn a_promise_to_look_cut_short_before_any_lookup_leaves_history() {
    assert_eq!(cut_short_in_history("Let me look that up.", &[]), "");
    assert_eq!(cut_short_in_history("Good question. Let me look that up.", &[]), "Good question.");
    assert_eq!(cut_short_in_history("Nairobi is big.", &[]), "Nairobi is big.");
    let looked = [Skill::Lookup { query: "tech news".into() }];
    assert_eq!(cut_short_in_history("Let me look that up.", &looked), "Let me look that up.", "the lookup went out");
}
