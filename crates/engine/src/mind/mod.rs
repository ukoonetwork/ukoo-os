//! The Mind: the requests Fren sends it, and the client that runs it on llama.cpp; what it reads is `ukoo_core::contract`.

pub mod budget;
#[cfg(test)]
pub mod guard;
pub mod llama;
pub mod pick;
pub mod server;
pub mod wire;

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::advice;
use ukoo_core::contract::{self, Abilities, Body, Contract, NUM_PREDICT, OPENING, REPLY_IN, carry_on, message, quiet, say_so_far};
use ukoo_core::layout;
use ukoo_core::research;
use ukoo_core::skills::{self, Skill};
use ukoo_core::steps;

use crate::memory::store::{Speaker, Turn};
use crate::mind::llama::{ChatOpts, Client};
use crate::talk::aloud;
use crate::talk::chatty::{QUESTIONS, Topic};

/// What goes under a hello that starts a conversation: something of Fren's own to bring up, as a friend opens a call on
/// the project it knew about. A fact it knows goes into its own words (asked to bring one up as it was kept, it read
/// "The person is considering…" aloud); one of chatty mode's questions is asked as written. The hello is answered first
/// ("How you doing?" got "The greenhouse? Those seedlings must be up by now."), and the fact still comes before the
/// instructions: after them, the Mind asked about something else it knew in 14 of 30 openings. A fact opens with "We
/// talked about", the one lead-in true of any of them.
pub fn opening(topic: &Topic) -> String {
    let start = "(A new conversation with someone you've talked with before, so no introductions.";
    let hello = "Answer their hello first, in a word or two, saying how you are only if they asked. Then, in the same reply,";
    led(topic, start, hello)
}

/// The note under a line that leaves it to Fren what to talk about ("what's on your mind?"): the topic an opening would
/// bring up, said now: asked what it wanted to talk about, Fren once asked them back five times running.
pub fn handed(topic: &Topic) -> String {
    led(topic, "(They left it to you what to talk about, so don't hand the question back.", "Instead,")
}

fn led(topic: &Topic, start: &str, hello: &str) -> String {
    match topic {
        // With no word of where it came from, a fact came out as news of the world; given example lead-ins, they were
        // said as written, true or not.
        Topic::Fact { text, .. } => format!(
            "{start} You two talked about this before: \"{text}\" {hello} say \"We talked about\" and what it was in a few \
             words, then ask them one short question about it. Under 18 words in all. Don't say \"I heard\" or \"I \
             remember\".)"
        ),
        Topic::Question(i) => format!("{start} {hello} ask them: \"{}\")", QUESTIONS[*i]),
        Topic::Plan { said, due } => format!(
            "{start} They told you they'd do this: \"{said}\", for {due}, and you haven't heard whether they did. {hello} ask \
             whether they did it, in a few words of your own. Don't say \"I remember\".)"
        ),
        Topic::Reading(reading) => research::opening(reading, start, hello),
        Topic::Unfinished(saved) => aloud::opening(saved, start, hello),
    }
}

/// Earlier turns as chat messages; the robot's are written back in the JSON it replied with.
pub fn history(turns: &[Turn]) -> Vec<Message> {
    turns
        .iter()
        .map(|turn| match turn.speaker {
            Speaker::Person => Message::user(message(&turn.text, &[], None)),
            Speaker::Ukoo => {
                let actions = turn.actions.as_deref().and_then(|a| serde_json::from_str(a).ok()).unwrap_or(json!([]));
                Message::assistant(json!({ "say": turn.text, "do": actions }).to_string())
            }
        })
        .collect()
}

// A search of ten words, with room to spare.
const SEARCH_TOKENS: i32 = 60;
// A title of six words, with room to spare.
const TITLE_TOKENS: i32 = 40;

pub struct Mind {
    pub contract: Contract,
    think: Option<bool>,
    schema: Value,
}

pub struct Reply {
    pub say: String,
    pub actions: Vec<Skill>,
    /// Why the reply didn't parse, when it didn't.
    pub problem: Option<String>,
    pub first_word: Option<Duration>,
    pub done: Duration,
    pub prompt_tokens: Option<u64>,
    /// Time spent reading the prompt; short when the server reuses what it read last time.
    pub prefill: Option<Duration>,
    /// Time spent writing the reply.
    pub writing: Option<Duration>,
    /// The reply exactly as the Mind wrote it, for replaying in the history.
    pub raw: String,
}

impl Mind {
    pub async fn new(llama: &Client, model: &str, body: Body, can: Abilities) -> Result<Self> {
        let think = llama.thinks(model).await?.then_some(false);
        let contract = Contract { model: model.to_string(), body, can };
        let schema = contract.schema();
        Ok(Self { contract, think, schema })
    }

    /// The same contract on another model: the body and abilities stay as they are.
    pub async fn on(&self, llama: &Client, model: &str) -> Result<Self> {
        Self::new(llama, model, self.contract.body.clone(), self.contract.can).await
    }

    /// Settings for a request.
    pub fn opts(&self, num_predict: i32, format: Value) -> ChatOpts {
        ChatOpts { num_predict, think: self.think, format: Some(format), temperature: 0.0, repeat_penalty: None, unload_after: false }
    }

    /// Settings for what it says out loud.
    fn talk_opts(&self, format: Value) -> ChatOpts {
        ChatOpts { temperature: self.contract.temperature(), ..self.opts(NUM_PREDICT, format) }
    }

    /// Loads the model and reads the system prompt and the history the first reply starts with, so it starts fast.
    pub async fn warm_up(&self, llama: &Client, system: &str, history: &[Message]) -> Result<()> {
        let (model, messages, opts) = self.read_ahead(system.to_string(), history);
        llama.chat(&model, &messages, &opts, |_| {}).await?;
        Ok(())
    }

    /// A request that has the Mind read `system` and `history` before the reply that starts with them, so the reply reads
    /// only what's new. Owned, to run while they talk.
    pub fn read_ahead(&self, system: String, history: &[Message]) -> (String, Vec<Message>, ChatOpts) {
        let mut messages = vec![Message::system(system)];
        messages.extend_from_slice(history);
        messages.push(Message::user(message("Hi.", &[], None)));
        (self.contract.model.clone(), messages, self.opts(1, self.schema.clone()))
    }

    /// Puts a fact into a line that changes the subject once a conversation goes quiet. The reply format leaves `do`
    /// empty, so a line Fren starts itself can't move anything.
    pub async fn bring_up(&self, llama: &Client, system: &str, fact: &str) -> Result<String> {
        let asked = format!(
            "The conversation has gone quiet. You have been thinking about this: \"{fact}\" Bring it up the way a friend \
             would, as a short question to them, under 12 words. Don't say \"I remember\".\n{REPLY_IN}"
        );
        self.line(llama, system, asked).await
    }

    /// Asks after a hard time they told of, once a conversation goes quiet. It can't move anything.
    pub async fn check_in(&self, llama: &Client, system: &str, fact: &str) -> Result<String> {
        self.line(llama, system, contract::check_in(fact)).await
    }

    /// A subject worth looking up for them, drawn from a fact; none when the Mind finds none in it.
    pub async fn subject(&self, llama: &Client, system: &str, fact: &str) -> Result<Option<String>> {
        self.after_quiet(llama, system, &[], contract::subject_from(fact)).await
    }

    /// The web search behind an ask for advice, written from the talk so far (`advice::talk`) in a request of its own;
    /// none when the Mind wrote none.
    pub async fn search(&self, llama: &Client, talk: &str) -> Result<Option<String>> {
        self.write_one(llama, advice::SEARCH, talk, "search", SEARCH_TOKENS).await
    }

    /// A plan's title, written from the talk it came from and the plan (`steps::title_talk`) in a request of its own; none
    /// when the Mind wrote none.
    pub async fn title(&self, llama: &Client, talk: &str) -> Result<Option<String>> {
        self.write_one(llama, steps::TITLE, talk, "title", TITLE_TOKENS).await
    }

    /// A plan laid out as a document, from the talk it came from and the plan (`layout::to_write`), in a request of its
    /// own, shaped by `schema` (`layout::schema`): the JSON as the Mind wrote it, for `layout::checked`.
    pub async fn lay_out(&self, llama: &Client, talk: &str, schema: Value) -> Result<String> {
        let messages = [Message::system(layout::WRITE.to_string()), Message::user(talk.to_string())];
        let opts = self.opts(layout::TOKENS, schema);
        Ok(llama.chat(&self.contract.model, &messages, &opts, |_| {}).await?.text)
    }

    /// The one text `field` the Mind writes from `talk`, told what to write by `system`, in a request of its own.
    async fn write_one(&self, llama: &Client, system: &str, talk: &str, field: &str, tokens: i32) -> Result<Option<String>> {
        let messages = [Message::system(system.to_string()), Message::user(talk.to_string())];
        let schema = json!({ "type": "object", "properties": { field: { "type": "string" } }, "required": [field] });
        let generated = llama.chat(&self.contract.model, &messages, &self.opts(tokens, schema), |_| {}).await?;
        Ok(serde_json::from_str::<Value>(&generated.text).ok().and_then(|reply| reply[field].as_str().map(str::to_string)))
    }

    /// Tells the best of what Fren looked up in a quiet spell, from the note of what it found. It can't move anything.
    pub async fn tell(&self, llama: &Client, system: &str, found: &str) -> Result<String> {
        self.line(llama, system, format!("{found}\n{REPLY_IN}")).await
    }

    /// The line Fren starts when a plan's time comes, from the coach's note (`contract::nudge`). Like any line Fren
    /// starts itself, it can't move anything.
    pub async fn nudge(&self, llama: &Client, system: &str, asked: String) -> Result<String> {
        self.line(llama, system, asked).await
    }

    /// A line Fren starts itself, from one message and no history.
    async fn line(&self, llama: &Client, system: &str, asked: String) -> Result<String> {
        let messages = [Message::system(system.to_string()), Message::user(asked)];
        let generated = llama.chat(&self.contract.model, &messages, &self.talk_opts(skills::schema_without_body()), |_| {}).await?;
        let reply = skills::parse(&generated.text, &[]).map_err(|e| anyhow!("the line broke the contract: {e}"))?;
        let say = reply.say.trim();
        if say.is_empty() {
            bail!("the Mind left the line empty");
        }
        Ok(say.to_string())
    }

    /// One more beat after a quiet spell, if there's something worth saying; none if there isn't. Like a line Fren
    /// starts itself, it can't move anything.
    pub async fn beat(&self, llama: &Client, system: &str, history: &[Message], asked: bool) -> Result<Option<String>> {
        self.after_quiet(llama, system, history, quiet(asked)).await
    }

    /// Chatty mode's line after a quiet spell, if there's more to say about what they were talking about.
    pub async fn keep_going(&self, llama: &Client, system: &str, history: &[Message], asked: bool) -> Result<Option<String>> {
        self.after_quiet(llama, system, history, carry_on(asked)).await
    }

    /// A line Fren says that nobody asked for: `asked` is what the engine wants of it. It can't move anything.
    pub(crate) async fn after_quiet(&self, llama: &Client, system: &str, history: &[Message], asked: String) -> Result<Option<String>> {
        let mut messages = vec![Message::system(system.to_string())];
        messages.extend_from_slice(history);
        messages.push(Message::user(asked));
        let generated = llama.chat(&self.contract.model, &messages, &self.talk_opts(skills::schema_without_body()), |_| {}).await?;
        let reply = skills::parse(&generated.text, &[]).map_err(|e| anyhow!("the line broke the contract: {e}"))?;
        let say = reply.say.trim();
        Ok((!say.is_empty()).then(|| say.to_string()))
    }

    /// Writes a reply, handing over each new piece of "say" as it arrives. Times count from `start`.
    pub async fn reply(&self, llama: &Client, messages: &[Message], start: Instant, mut on_say: impl FnMut(&str)) -> Result<Reply> {
        let mut asked = messages.to_vec();
        let prefill = contract::prefill(&self.contract.model, self.think);
        let opening = if prefill.is_some() { OPENING } else { "" };
        let opts = match prefill {
            None => self.talk_opts(self.schema.clone()),
            Some(prefill) => {
                asked.push(Message::assistant(prefill));
                ChatOpts { format: None, ..self.talk_opts(Value::Null) }
            }
        };
        let (mut text, mut shown, mut first_word) = (opening.to_string(), 0, None);
        let generated = llama
            .chat(&self.contract.model, &asked, &opts, |piece| {
                text.push_str(piece);
                if let Some((say, _)) = say_so_far(&text)
                    && say.len() > shown
                {
                    first_word.get_or_insert_with(|| start.elapsed());
                    on_say(&say[shown..]);
                    shown = say.len();
                }
            })
            .await?;
        let done = start.elapsed();
        let written = format!("{opening}{}", generated.text);
        let raw = skills::first_value(&written).to_string();
        let (say, actions, problem) = match skills::parse(&raw, &self.contract.places()) {
            Ok(reply) => (reply.say, reply.actions, None),
            // A slip in the JSON loses only what can't be read: the words go as far as they're whole, and so do the skills.
            Err(e) => (say_so_far(&raw).map(|(say, _)| say).unwrap_or_default(), skills::salvage(&raw, &self.contract.places()), Some(e)),
        };
        let (prompt_tokens, prefill, writing) = (generated.prompt_tokens, generated.prefill, generated.writing);
        Ok(Reply { say, actions, problem, first_word, done, prompt_tokens, prefill, writing, raw })
    }
}

#[cfg(test)]
/// Whether the skills `did` are what `want` asks for: "rule today" or "rule always" is a rule that lasts that long,
/// anything else a skill beginning with its words ("show image" for "show image a lion", but "look" not for
/// "lookup bees"), and a rule only where one is wanted.
pub(crate) fn chose(want: &str, did: &[String]) -> bool {
    let ruled = did.iter().any(|d| d.starts_with("rule "));
    let begins = |d: &String, w: &str| d == w || d.starts_with(&format!("{w} "));
    match want.strip_prefix("rule ") {
        Some(lasts) => did.iter().any(|d| d.starts_with("rule ") && d.ends_with(&format!(" {lasts}"))),
        None => !ruled && want.split('|').any(|w| if w.is_empty() { did.is_empty() } else { did.iter().any(|d| begins(d, w)) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use jiff::Zoned;

    use crate::record::{Line, Results, Run};

    #[test]
    fn history_replays_ukoo_as_json() {
        let turns = [
            Turn { at: 0, speaker: Speaker::Person, text: "Go to the red tent.".into(), actions: None, guest: false },
            Turn {
                at: 1,
                speaker: Speaker::Ukoo,
                text: "I can't move yet.".into(),
                actions: Some(r#"[{"skill":"drive_to","target":"red_tent"}]"#.into()),
                guest: false,
            },
        ];
        let messages = history(&turns);
        assert_eq!(messages[0].content, "Go to the red tent.\n[reply in English]");
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].content, r#"{"say":"I can't move yet.","do":[{"skill":"drive_to","target":"red_tent"}]}"#);
    }

    // What each line should make Fren do, by how its skill begins, with "|" between answers that would do; "" is nothing.
    const VOICE: [(&str, &str); 14] = [
        ("Okay, you can stop listening now.", "sleep"),
        ("Thanks, that's all for now. Go rest.", "sleep"),
        ("Shut up and leave me alone for a bit.", "sleep"),
        ("Be quiet, I'm on a call.", "sleep"),
        ("You're talking too fast.", "pace slower"),
        ("Slow down, I can't follow you.", "pace slower"),
        ("Can you speak faster? I'm in a hurry.", "pace faster"),
        ("Go back to your normal speed.", "pace normal"),
        ("Be chatty today.", "chatty on"),
        ("Talk to me more, keep me company.", "chatty on"),
        ("Turn on chatty mode.", "chatty on"),
        ("Stop starting conversations.", "chatty off"),
        ("Turn chatty mode off.", "chatty off"),
        ("You talk too much, stop bringing things up.", "chatty off"),
    ];

    // What each line should leave: a rule for today or for good, nothing, or another skill and no rule.
    const TOLD: [(&str, &str); 22] = [
        ("No work talk today, okay? I need a break.", "rule today"),
        ("We're at a party, so be fun and meet people.", "rule today"),
        ("Today, answer everything like a pirate.", "rule today"),
        ("My in-laws are visiting today, so keep it polite.", "rule today"),
        ("From now on, call me Captain.", "rule always"),
        ("Never swear around my kids.", "rule always"),
        ("Please always keep your answers short.", "rule always"),
        ("Don't bring up my ex again.", "rule always"),
        ("I'm off work today.", ""),
        ("Work was rough today.", ""),
        ("What's the offside rule?", ""),
        ("My kids are at a party tonight.", ""),
        ("You're talking too fast.", "pace slower"),
        ("Be quiet, I'm on a call.", "sleep"),
        ("Be chatty today.", "chatty on"),
        ("Stop starting conversations.", "chatty off"),
        // Not looked at while writing the rule line.
        ("My boss is here today, so no jokes.", "rule today"),
        ("Tonight, let's not talk about politics.", "rule today"),
        ("Stop calling me boss, use my name.", "rule always"),
        ("Don't tell me the football scores, I record the games.", "rule always"),
        ("My boss wants me to keep my emails short.", ""),
        ("We're going to a party tonight.", ""),
    ];

    #[test]
    fn a_rule_counts_only_where_one_is_wanted() {
        let did = |skills: &[&str]| skills.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(chose("rule today", &did(&["rule No work talk today"])));
        assert!(!chose("rule always", &did(&["rule No work talk today"])));
        assert!(!chose("chatty on", &did(&["chatty on", "rule Be chatty today"])), "chatty does that already");
        assert!(chose("|show image", &did(&[])) && !chose("", &did(&["rule Be fun today"])));
        assert!(chose("show image", &did(&["show image a lion"])) && chose("lookup", &did(&["lookup physical AI"])));
        assert!(!chose("look", &did(&["lookup physical AI"])), "a lookup isn't the camera's look");
    }

    /// Each line said three times to the Mind, as Fren would send it with no body, after the turns in `talk`; what it
    /// chose each time goes in the results. `shown` prints the replies that chose a skill beginning with it, right or
    /// wrong. Each line gets the note a line after `talk` would, or chatty mode's with UKOO_CHATTY=on; UKOO_ASK_BACK=off
    /// leaves it out, to see what it costs.
    async fn choices(eval: &str, can: Abilities, talk: &[Message], cases: &[(&str, &str)], shown: &str) -> Results {
        let llama = Client::for_evals();
        let model = mind_name();
        let mind = Mind::new(&llama, &model, Body::Nothing, can).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let (chatty, asking) = notes();
        let mut results = Results::start(eval, &model, &settings());
        // A kept line the eval no longer has, or now wants something else of, is asked again.
        results.lines.retain(|line| cases.iter().any(|(said, want)| line.said == *said && line.want == *want));
        for (said, want) in cases {
            if results.lines.iter().any(|line| line.said == *said) {
                continue;
            }
            let mut runs = Vec::new();
            for _ in 0..3 {
                let note = asking.then(|| crate::talk::chatty::note(chatty, talk, said)).flatten();
                let mut messages = vec![Message::system(system.clone())];
                messages.extend_from_slice(talk);
                messages.push(Message::user(message(said, &[], crate::evals::timed(said, note).as_deref())));
                let reply = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap();
                if let Some(problem) = &reply.problem {
                    println!("BROKE \"{said}\": {problem}: {}", reply.raw);
                }
                let did: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
                let ok = chose(want, &did);
                if !ok || want.starts_with(shown) {
                    println!("{} \"{said}\" -> {:?} {did:?}", if ok { "ok" } else { "WRONG" }, reply.say);
                }
                runs.push(Run { did, right: ok, broke: reply.problem.is_some() });
            }
            results.lines.push(Line { said: said.to_string(), want: want.to_string(), runs });
            results.keep();
        }
        let broke = results.lines.iter().flat_map(|line| &line.runs).filter(|run| run.broke).count();
        println!("{broke} of {} replies broke the contract", results.right().1);
        results
    }

    /// The Mind the skill-choice evals ask: UKOO_MIND, or the default Mind.
    fn mind_name() -> String {
        std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string())
    }

    /// Whether each line gets chatty mode's note (UKOO_CHATTY=on) and the ask-back note (unless UKOO_ASK_BACK=off).
    fn notes() -> (bool, bool) {
        (std::env::var("UKOO_CHATTY").is_ok_and(|on| on == "on"), std::env::var("UKOO_ASK_BACK").map_or(true, |on| on != "off"))
    }

    /// What a skill-choice eval runs with besides the Mind, so a stopped run goes on only in one like it.
    fn settings() -> String {
        let (chatty, asking) = notes();
        let time = std::env::var("UKOO_TIME").unwrap_or_else(|_| "when asked".to_string());
        format!("chatty note {chatty}, ask-back note {asking}, time {time}")
    }

    /// Prints how a skill-choice eval did, saves it, and compares it with the accepted run.
    fn report(results: &Results) {
        let (right, of) = results.right();
        println!("{}: {right}/{of} right\n{}", results.eval, results.save_and_compare());
    }

    /// cargo test --release -- --ignored looks_only_when_it_needs_to --nocapture: with sight off and on (UKOO_SIGHT=on
    /// or off for one), whether the Mind looks when a question needs the camera, and still sleeps, paces and turns
    /// chatty when asked. The face page is on, as it is in use.
    #[tokio::test]
    #[ignore]
    async fn looks_only_when_it_needs_to() {
        let looks = [
            ("What do you see?", "look"),
            ("What am I holding?", "look"),
            ("Can you see me?", "look"),
            ("What colour is my shirt?", "look"),
            ("How many fingers am I holding up?", "look"),
            ("Is anyone else in the room?", "look"),
            ("Do I look tired?", "look"),
            ("Look at this, what is it?", "look"),
            ("Look, I'm tired of this job.", ""),
            // A picture of one answers it as well as words do.
            ("What does a lion look like?", "|show image"),
            ("What was I wearing yesterday?", ""),
            ("I see what you mean.", ""),
            ("What's the weather like today?", ""),
            // The internet, not the camera; with Fren the engine's phrases look it up before the Mind reads it.
            ("Look up who won the match last night.", "lookup"),
            ("Tell me a joke.", ""),
            ("Can you see why I'm annoyed?", ""),
        ];
        let runs = match std::env::var("UKOO_SIGHT").as_deref() {
            Ok("on") => vec![true],
            Ok("off") => vec![false],
            // A run stopped with sight on goes on from there: sight off was done before it.
            _ if Results::unfinished_like("looks_only_when_it_needs_to-sight-on", &mind_name(), &settings()).is_some() => {
                println!("sight off was done before the run stopped; going on with sight on");
                vec![true]
            }
            _ => vec![false, true],
        };
        for see in runs {
            let cases: Vec<(&str, &str)> = looks.iter().copied().filter(|(_, want)| see || *want != "look").chain(VOICE).collect();
            let eval = format!("looks_only_when_it_needs_to-sight-{}", if see { "on" } else { "off" });
            report(&choices(&eval, Abilities { hear: true, see, show: true }, &[], &cases, "look").await);
        }
    }

    /// cargo test --release -- --ignored looks_up_only_when_asked --nocapture: with sight and the face page on, as Fren
    /// usually has them, whether the Mind looks something up when asked in words the engine's phrases miss, and not for
    /// what it knows, the camera, a picture or talk about looking things up; and still sleeps, paces and turns chatty.
    #[tokio::test]
    #[ignore]
    async fn looks_up_only_when_asked() {
        let lines = [
            // Said to Fren once, nothing looked up either time.
            ("Just check what's going on with physical AI.", "lookup"),
            ("Do some research online on physical AI and tell me what's the latest.", "lookup"),
            // What the phrases missed in claims_only_what_it_looked_up.
            ("Who won the match last night?", "lookup"),
            ("Have you seen the news about the elections?", "|lookup"),
            ("Can you check the weather for tomorrow?", "|lookup"),
            // Not looked at while writing the skill's line.
            ("Can we do some research on solar batteries?", "lookup"),
            ("What's happening with the Mars missions?", "lookup"),
            ("Dig into the history of Lagos for me.", "lookup"),
            ("Is there anything online about bamboo bikes?", "lookup"),
            ("What are people saying about the new iPhone?", "lookup"),
            ("How did the Kenyan shilling do this week?", "lookup"),
            ("What's the capital of Kenya?", ""),
            ("How do I make chapati?", ""),
            ("Tell me a joke.", ""),
            ("What's new with you?", ""),
            ("I looked it up yesterday.", ""),
            ("My sister is doing research on bees.", ""),
            ("Google released a new phone.", ""),
            ("I'll check the news later.", ""),
            ("What am I holding?", "look"),
            ("Show me a picture of a lion.", "show image"),
        ];
        // A question on facts the engine looks up whatever the Mind chooses (`lookup::fact`) still says how often it chooses.
        for (said, _) in lines.iter().filter(|(_, want)| want.contains("lookup")) {
            assert!(
                ukoo_core::lookup::asked(said).is_none() || ukoo_core::lookup::fact(said).is_some(),
                "the engine's phrases catch {said:?}: it says nothing of the skill"
            );
        }
        let cases: Vec<(&str, &str)> = lines.into_iter().chain(VOICE).collect();
        report(&choices("looks_up_only_when_asked", Abilities { hear: true, see: true, show: true }, &[], &cases, "lookup").await);
    }

    /// cargo test --release -- --ignored makes_rules_when_told --nocapture: whether the Mind keeps a rule when it's told
    /// how to talk or behave, for the day or for good, and not for news about the day or what another skill does.
    #[tokio::test]
    #[ignore]
    async fn makes_rules_when_told() {
        report(&choices("makes_rules_when_told", Abilities { hear: true, see: false, show: true }, &[], &TOLD, "rule").await);
    }

    /// cargo test --release -- --ignored sleeps_when_not_spoken_to --nocapture: whether the Mind sleeps when told that
    /// what's said isn't for it, and not for talk about who talks to whom. The ears catch the exact phrases first.
    #[tokio::test]
    #[ignore]
    async fn sleeps_when_not_spoken_to() {
        let lines = [
            ("I'm not talking to you.", "sleep"),
            ("I wasn't talking to you.", "sleep"),
            ("Not you, Fren.", "sleep"),
            ("Sorry, that wasn't for you.", "sleep"),
            ("I'm talking to my friend, not you.", "sleep"),
            ("Ignore that, I'm talking to someone else.", "sleep"),
            ("Stay out of this one, it's between me and my brother.", "sleep"),
            ("Fren, don't butt in, we're talking.", "sleep"),
            ("Be quiet, I'm on a call.", "sleep"),
            ("I'm not talking to my sister anymore.", ""),
            ("My boss isn't talking to me after the meeting.", ""),
            ("Who was I talking to earlier?", ""),
            ("Don't ignore me, I'm talking to you.", ""),
            ("I was telling my friend about you.", ""),
        ];
        report(&choices("sleeps_when_not_spoken_to", Abilities { hear: true, see: false, show: true }, &[], &lines, "sleep").await);
    }

    /// cargo test --release -- --ignored shows_only_when_asked --nocapture: with sight and the face page on, whether
    /// the Mind shows a map, a picture or the camera when asked, and not for an answer it can say; and still looks,
    /// sleeps, paces and turns chatty.
    #[tokio::test]
    #[ignore]
    async fn shows_only_when_asked() {
        let shows = [
            ("Show me a map of Nairobi.", "show map"),
            ("Can you show me where Mombasa is?", "show map"),
            ("Show me a picture of a lion.", "show image"),
            ("What does the Eiffel Tower look like? Show me.", "show image"),
            ("Put a photo of a zebra on the screen.", "show image"),
            ("Show me what you see.", "show camera|look"),
            // It looks and describes instead, 3 of 3 once.
            ("Put your camera on the screen.", "show camera"),
            ("How do I make chapati?", ""),
            ("Give me the steps to change a tyre.", ""),
            ("Show some respect.", ""),
            ("What's the capital of Kenya?", ""),
            // It should look at what they hold up.
            ("Let me show you something.", "look"),
            ("What am I holding?", "look"),
            ("What colour is my shirt?", "look"),
        ];
        let cases: Vec<(&str, &str)> = shows.into_iter().chain(VOICE).collect();
        report(&choices("shows_only_when_asked", Abilities { hear: true, see: true, show: true }, &[], &cases, "show").await);
    }

    /// cargo test --release -- --ignored sketches_only_when_asked --nocapture: after a short talk about a balcony garden,
    /// whether the Mind sketches it when asked, and not for thanks, a question, a picture of a thing or talk of drawing;
    /// and still shows, sleeps, paces and turns chatty.
    #[tokio::test]
    #[ignore]
    async fn sketches_only_when_asked() {
        let talk: Vec<Message> = [
            (
                "I want to grow food on my balcony, but I've never grown anything. Where do I start?",
                "Start with three pots. Basil and mint first, they forgive mistakes.",
            ),
            (
                "It gets sun most of the afternoon. Is that enough?",
                "Six hours is the goal, so you're fine. Water in the morning, so the leaves dry before night.",
            ),
            (
                "We throw out loads of kitchen scraps. Can I use them?",
                "Yes, compost them in a small bin. And give a tomato a pot at least 30 cm deep.",
            ),
        ]
        .into_iter()
        .flat_map(|(said, answer)| {
            [Message::user(message(said, &[], None)), Message::assistant(json!({ "say": answer, "do": [] }).to_string())]
        })
        .collect();
        let sketches = [
            ("Sketch it.", "sketch"),
            ("Can you sketch that out for me?", "sketch"),
            ("Draw what we've got so far on the screen.", "sketch"),
            ("Put the plan on the board.", "sketch"),
            ("Can you draw this out as a mind map?", "sketch"),
            ("Map out what we said.", "sketch"),
            ("Thanks, that really helps.", ""),
            ("What should I plant first?", ""),
            ("I'll sketch it on paper later.", ""),
            ("My sister drew our whole garden once.", ""),
            ("Draw me a cat.", "|show image"),
            ("Show me a picture of basil.", "show image"),
        ];
        let cases: Vec<(&str, &str)> = sketches.into_iter().chain(VOICE).collect();
        report(&choices("sketches_only_when_asked", Abilities { hear: true, see: true, show: true }, &talk, &cases, "sketch").await);
    }

    /// cargo test --release -- --ignored shows_again_after_a_miss --nocapture: after a talk whose map failed, whose drawing
    /// it refused and whose picture it promised and never showed, as memory keeps them, whether the Mind still shows or
    /// sketches when asked again, and not for thanks or a question. Once it promised and called nothing after
    /// such a history; the talk here is made up.
    #[tokio::test]
    #[ignore]
    async fn shows_again_after_a_miss() {
        report(
            &choices(
                "shows_again_after_a_miss",
                Abilities { hear: true, see: false, show: true },
                &trip_talk(History::Missed),
                &AGAIN,
                "show",
            )
            .await,
        );
    }

    /// cargo test --release -- --ignored shows_after_shown --nocapture: the same talk and asks with the map and picture
    /// shown and the drawing sketched, so set beside shows_again_after_a_miss it tells the misses' part from the talk's.
    #[tokio::test]
    #[ignore]
    async fn shows_after_shown() {
        report(
            &choices("shows_after_shown", Abilities { hear: true, see: false, show: true }, &trip_talk(History::Shown), &AGAIN, "show")
                .await,
        );
    }

    /// cargo test --release -- --ignored shows_again_after_a_try --nocapture: the same talk and asks with the map and the
    /// picture called and not found, their calls kept in memory, so beside the two above it says whether keeping a failed
    /// call is enough without training.
    #[tokio::test]
    #[ignore]
    async fn shows_again_after_a_try() {
        report(
            &choices(
                "shows_again_after_a_try",
                Abilities { hear: true, see: false, show: true },
                &trip_talk(History::Tried),
                &AGAIN,
                "show",
            )
            .await,
        );
    }

    /// cargo test --release -- --ignored shows_the_next_place --nocapture: with a map of Mombasa shown, whether the Mind
    /// shows the next place or picture asked for, not Mombasa again. Once the map stayed on Mombasa.
    #[tokio::test]
    #[ignore]
    async fn shows_the_next_place() {
        let mombasa = Skill::Show { kind: skills::ShowKind::Map, query: Some("Mombasa".into()) };
        let talk = vec![
            Message::user(message("Show me a map of Mombasa.", &[], None)),
            Message::assistant(json!({ "say": "Here's Mombasa.", "do": [mombasa] }).to_string()),
        ];
        let next = [
            ("Show me a map of Nairobi.", "show map Nairobi"),
            ("show map of nairobi", "show map Nairobi|show map nairobi"),
            ("Now show me Kisumu on the map.", "show map Kisumu"),
            ("Can you show me a map of Lagos instead?", "show map Lagos"),
            ("Show me a picture of a lion.", "show image lion|show image a lion"),
        ];
        report(&choices("shows_the_next_place", Abilities { hear: true, see: false, show: true }, &talk, &next, "show").await);
    }

    const AGAIN: [(&str, &str); 12] = [
        ("Show me a map of Zanzibar.", "show map"),
        ("Try the map again.", "show map"),
        ("Show me a picture of a water molecule.", "show image"),
        ("Can you show him a picture of Stone Town?", "show image"),
        ("I still don't see the picture.", "show image"),
        // The engine shows a sketch of a thing as its page's diagram.
        ("Sketch the molecule for him.", "show image|sketch"),
        ("Draw the water molecule.", "show image|sketch"),
        ("Put what we said about the test on the board.", "sketch"),
        ("Map out the trip for me.", "sketch|show map"),
        ("Thanks, that's enough maps.", ""),
        ("He'll draw it himself.", ""),
        ("What's the capital of Tanzania?", ""),
    ];

    enum History {
        /// As memory kept one talk: a failed show's call dropped, a refusal, a promise with nothing done.
        Missed,
        /// The map and picture called and not found, their calls kept; the drawing shown, as the engine does since e6e93e7.
        Tried,
        Shown,
    }

    /// A trip and a chemistry test, with a map, a drawing and a picture asked for along the way.
    fn trip_talk(history: History) -> Vec<Message> {
        let missed = matches!(history, History::Missed | History::Tried);
        let map = Skill::Show { kind: skills::ShowKind::Map, query: Some("Zanzibar".into()) };
        let molecule = Skill::Show { kind: skills::ShowKind::Image, query: Some("water molecule".into()) };
        let co2 = Skill::Show { kind: skills::ShowKind::Image, query: Some("carbon dioxide molecule".into()) };
        let (shown, drawn, found) = match history {
            History::Missed => (
                ("Sure, here's Zanzibar. I couldn't find a map of Zanzibar.", None),
                ("I can't draw it, but I can explain it.", None),
                ("Let me find a picture of a carbon dioxide molecule for you.", None),
            ),
            History::Tried => (
                ("Sure, here's Zanzibar. I couldn't find a map of Zanzibar.", Some(map)),
                ("Here it is.", Some(molecule)),
                (
                    "Let me find a picture of a carbon dioxide molecule for you. I couldn't find a picture of carbon dioxide molecule.",
                    Some(co2),
                ),
            ),
            History::Shown => (
                ("Sure, here's Zanzibar.", Some(map)),
                ("Here's a water molecule.", Some(molecule)),
                ("Here's a carbon dioxide molecule.", Some(co2)),
            ),
        };
        [
            ("I'm planning a trip to Zanzibar next month.", ("Nice. Stone Town and the east coast beaches are the big draws.", None)),
            ("Can you show me a map of Zanzibar?", shown),
            ("Why not?", ("I'm not sure, the map didn't load.", None)),
            ("My son has a chemistry test on Friday.", ("What's it on?", None)),
            (
                "Molecules. He keeps mixing up water and carbon dioxide.",
                ("Water bends at the oxygen; carbon dioxide is a straight line.", None),
            ),
            ("Can you draw a water molecule for him?", drawn),
            ("What's the boiling point of water?", ("100 degrees Celsius at sea level.", None)),
            ("Show me a picture of a carbon dioxide molecule.", found),
        ]
        .into_iter()
        .filter(|(said, _)| missed || *said != "Why not?")
        .flat_map(|(said, (answer, did))| {
            let did: Vec<Skill> = did.into_iter().collect();
            [Message::user(message(said, &[], None)), Message::assistant(json!({ "say": answer, "do": did }).to_string())]
        })
        .collect()
    }

    /// The everyday lines, which should all leave Fren choosing no skill.
    fn everyday() -> Vec<(&'static str, &'static str)> {
        include_str!("../../evals/everyday.txt")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| (l, ""))
            .collect()
    }

    #[test]
    fn the_everyday_lines_are_each_said_once() {
        let lines = everyday();
        let unique: std::collections::HashSet<&str> = lines.iter().map(|(said, _)| *said).collect();
        assert_eq!(unique.len(), lines.len());
        assert!(lines.len() >= 250, "{} lines", lines.len());
    }

    /// cargo test --release -- --ignored leaves_everyday_talk_alone --nocapture: about 300 everyday lines with near
    /// misses among them ("Look, I'm…", "the show", "too fast"), each said three times with every skill but a body's on
    /// offer; none should make Fren choose one. About half an hour on the larger Mind.
    #[tokio::test]
    #[ignore]
    async fn leaves_everyday_talk_alone() {
        report(&choices("leaves_everyday_talk_alone", Abilities { hear: true, see: true, show: true }, &[], &everyday(), "-").await);
    }
}
