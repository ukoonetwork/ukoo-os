//! What goes to the Mind with someone's words: the memories recalled for them, and the engine's notes under them. An
//! opening, a lookup, research mode, the coach, a plan, a report, chatty mode, the time, the music and a fresh look each
//! decide their own.

use anyhow::Result;
use jiff::Zoned;
use ukoo_core::contract;
use ukoo_core::count;
use ukoo_core::lookup;
use ukoo_core::manners::{self, said_last};
use ukoo_core::music;
use ukoo_core::referral;
use ukoo_core::research::Raised;
use ukoo_core::{smaller, steps};

use crate::body::eyes;
use crate::memory::plans::{NewPlan, Plan, State};
use crate::memory::store::Store;
use crate::memory::{recall, research};
use crate::mind;
use crate::talk::advice;
use crate::talk::aloud::Riding;
use crate::talk::chat::{Parts, Seen};
use crate::talk::chatty;
use crate::talk::coach::{self, Answer, Caught, Correction, Table};
use crate::talk::library;
use crate::talk::lookup::{look_up, pointed_back, read_on};
use crate::talk::quiet::opening_topic;
use crate::talk::report;

/// What they said this turn, as the notes under their words need it.
pub(super) struct Words<'a> {
    pub(super) said: &'a str,
    /// Their last ask redone with what they said, when it corrects Fren's reply to that ask.
    pub(super) redone: Option<&'a str>,
    /// The words speech recognition wasn't sure of.
    pub(super) unsure: &'a [String],
    pub(super) now: &'a Zoned,
    pub(super) conversation: i64,
    /// This turn begins the conversation.
    pub(super) opens: bool,
    /// The plan Fren's line asked them about, when this answers it.
    pub(super) nudged: Option<i64>,
    pub(super) chatty: bool,
    /// Someone besides the owner is here, so nothing from memory goes under their words.
    pub(super) in_company: bool,
}

/// What goes to the Mind with their words.
pub(super) struct Under {
    pub(super) recall: recall::Recall,
    pub(super) notes: Vec<String>,
    /// They asked to follow a topic, so a reply saying it will keep them posted is true.
    pub(super) follows: bool,
    /// The unfinished reading an opening offered to go on with.
    pub(super) offered: Option<String>,
    /// They asked to look something up: the note on what was found, which the reply answers from.
    pub(super) looked_up: Option<String>,
    /// What that lookup found.
    pub(super) found: Option<lookup::Found>,
    /// They asked for a plan, so the one the reply lays out is kept and shown.
    pub(super) planned: bool,
    /// They wanted smaller steps for a step of the plan on the page: the plan and the step, from 1, the reply's go under.
    pub(super) smaller: Option<(i64, usize)>,
    /// What an earlier turn told or found, under their words again: the reply mustn't read it out.
    pub(super) carried: Option<String>,
}

/// The memories recalled for their words and the engine's notes under them. An opening, a lookup, research mode, the
/// coach and chatty mode each decide their own; what Fren tells or looks up stays with the next turns in `seen.reading`.
pub(super) async fn under_their_words(parts: Parts<'_>, seen: &mut Seen, words: Words<'_>) -> Result<Under> {
    let Parts { store, llama, mind, lookups, room, embedder, screen, .. } = parts;
    let Words { said, redone, unsure, now, conversation, opens, nudged, chatty, in_company } = words;
    let at = now.timestamp().as_second();
    let in_history = contract::remembered_in(&contract::history(&seen.messages));
    let request = recall::Request { current: Some(conversation), in_history: &in_history, ..recall::Request::new(said) };
    let recall = if in_company { recall::Recall::default() } else { recall::recall(store, llama, embedder, &request, now).await? };
    if !recall.lines.is_empty() {
        screen.note(&format!("remembered: {}", recall.lines.join(" | ")));
    }
    let fresh = seen
        .look
        .as_ref()
        .filter(|look| look.at.elapsed() < eyes::FRESH_FOR)
        .map(|look| contract::camera_note(&look.note, look.at.elapsed()));
    // A new conversation begun with only a hello opens on something of Fren's own, the way a friend picks up where you
    // left off. Words of their own stay theirs: told to follow those instead, the Mind tacked its topic on 6 times in 18.
    // A rule for today sets the day apart: a topic from memory, or a fixed question, could break it.
    let hello = opens && chatty::is_hello(said) && store.last_conversation(Some(conversation))?.is_some();
    // Left to pick what to talk about, Fren picks the same way: it asked them back five times running (holds_up_in_talk).
    let handed = !hello && chatty::hands_over(said);
    let opening = !in_company && (hello || handed) && !store.rules_for_today(at)?;
    let topic = if opening { opening_topic(store, now)? } else { None };
    if let Some(topic) = topic.as_ref().filter(|_| std::env::var_os("UKOO_TRACE").is_some()) {
        screen.note(&format!("trace: opening on \"{}\"", topic.text()));
    }
    // What Whisper wasn't sure of: the Mind checks a word that matters, the way a person says "Sorry, Wanjeku?".
    if !unsure.is_empty() {
        screen.note(&format!("unsure of: {}", unsure.join(", ")));
    }
    let unclear = contract::unsure(said, unsure);
    let coached = coached(parts, seen, nudged, said, now, conversation)?;
    // Asked about reminders, the Mind is shown the ones set.
    let reminders =
        (!in_company && coached.is_none() && contract::about_reminders(said)).then(|| reminders_note(store, now)).transpose()?;
    // Asked to look something up, Fren looks now: the Mind can't go online, so the note says what was found. With a body,
    // "look up" is a move.
    // With unasked lookups off, only words that ask in so many words go out.
    let unasked_ok = crate::talk::lookup::unasked(store)?;
    let looking = (topic.is_none() && matches!(mind.contract.body, contract::Body::Nothing))
        .then(|| if unasked_ok { lookup::asked(said) } else { lookup::outright(said) })
        .flatten();
    // Who's named is read only for a question already going out: "Is Amara coming today?" isn't news when Amara is their sister.
    let looking = match looking {
        Some(_) if unasked_ok => lookup::asked_knowing(said, &crate::talk::lookup::people(store, said)?),
        looking => looking,
    };
    // A topic to follow or drop, or "anything new?", is the engine's to catch: the Mind has no skill for it.
    let heard =
        if in_company || topic.is_some() || looking.is_some() { None } else { research::heard(store, said, seen.reading.as_ref(), at)? };
    if let Some(done) = heard.as_ref().and_then(|heard| heard.done.as_deref()) {
        screen.note(done);
    }
    let mut looked = match looking {
        Some(asked) => Some(look_up(store, lookups, screen, asked, conversation).await?),
        None => None,
    };
    let free = topic.is_none() && heard.is_none() && looked.is_none() && coached.is_none();
    // Wanting more guidance with a step of the plan on the page, they get its smaller steps: a step stays one line until
    // they ask.
    let in_view = seen.plan.filter(|_| free).map(|id| store.doc(id)).transpose()?.flatten();
    let smaller = in_view.and_then(|doc| {
        let step = smaller::asked(said, &doc.plan.steps, doc.next())?;
        Some((doc.id, step, steps::when(&doc.plan.steps[step - 1]).0))
    });
    // Asked for a report, or adding to one that waits, Fren says it's on it, and the engine reads up and writes it when
    // the talk pauses: left to the small Mind, it said "Got it. I'll create a DIY report" and nothing came. Asked to
    // see one again, it's shown.
    let reported = if free && smaller.is_none() {
        match seen.reports.heard(said, conversation, || pointed_back(store, conversation).ok().flatten()) {
            Some(note) => Some(note),
            None => report::again(parts, seen, said)?,
        }
    } else {
        None
    };
    let report_riding = seen.reports.riding();
    // Asked to lay out a plan, Fren writes it now: left to the small Mind, it said it could and asked what they wanted.
    let plan = free && smaller.is_none() && reported.is_none() && steps::asked(said, &said_last(&seen.messages));
    // Asked for more, Fren says more: told only "longer when asked", the small Mind said its short answer again. Just
    // after a lookup or a story it told, it reads on in the page the lookup or story came from.
    let more = topic.is_none() && heard.is_none() && looked.is_none() && !plan && reported.is_none() && contract::wants_more(said);
    // Asked what to do, Fren looks up what others did first: from memory, a small Mind says what anyone would. A name
    // the pages spell another way isn't taken for a mishearing: the search was the Mind's words, not theirs.
    let advising = unasked_ok && free && !plan && !more && smaller.is_none() && reported.is_none();
    let advised = if advising { advice::looked_up(parts, seen, said).await? } else { None };
    let unasked = advised.is_some();
    looked = looked.or(advised);
    let looked_up = looked.as_ref().map(|looked| looked.note.clone());
    let reading_on = match seen.reading.as_ref().filter(|raised| more && raised.just_told()) {
        Some(raised) => Some(read_on(lookups, screen, raised, &said_last(&seen.messages)).await),
        None => None,
    };
    // A story Fren told stays with the next turns, so "tell me more" gets the note instead of a guess. What was read on
    // takes its place, since it says there's no more to know.
    // A hello or thanks gets none of it, and keeps it for the line after: under "hi fren" the Mind said its answer again.
    let riding = if topic.is_none() && heard.is_none() && looked.is_none() && !manners::only_pleasantries(said) {
        seen.reading.as_mut().and_then(Raised::this_turn)
    } else {
        None
    };
    let riding = riding.filter(|_| !matches!(reading_on, Some(Ok(_))));
    let carried = riding.clone();
    let more_note = (more && reading_on.is_none()).then(|| contract::MORE_NOTE.to_string());
    let plan_note = plan.then(|| steps::NOTE.to_string());
    // Asked for a number of things, they get that many: with "keep your answers short" kept and a question asked back,
    // three dinner ideas came as two. A redone ask keeps its count: "Actually, I meant breakfast" got one.
    let counted = redone.map_or_else(|| count::asked_for(said), |redone| count::kept_in(redone, said));
    let smaller_note = smaller.as_ref().map(|(_, _, step)| smaller::note(step));
    // What was just read aloud stays with the next turns while the reading is paused, so "what does that word mean?"
    // gets the text.
    let read = seen.aloud.as_mut().map(Riding::this_turn);
    // When to ask back, or only keep them going, is the engine's call: left to the talk rules, it asked far less often
    // than the reference speaker and never only kept them going. An opening, a check of a word, a plan said back or what a lookup found
    // is enough already, and so is an ask for more, for a plan laid out or for a number of things.
    let note = (topic.is_none()
        && unclear.is_none()
        && heard.is_none()
        && looked.is_none()
        && coached.is_none()
        && reminders.is_none()
        && !more
        && !plan
        && smaller.is_none()
        && reported.is_none()
        && counted.is_none())
    .then(|| chatty::note(chatty, &seen.messages, said))
    .flatten();
    let time = contract::about_time(said).then(|| contract::time_note(now));
    // With a document open, the parts of it that may answer them go under their words.
    let document = match if in_company { Ok(None) } else { library::note(parts, seen, said).await } {
        Ok(note) => note,
        Err(e) => {
            screen.note(&format!("Couldn't search the open document: {e:#}"));
            None
        }
    };
    // Asked about the music, Fren says what it hears: the sound model reads the room's last 10 s, and only then.
    let music_note = match room.filter(|_| music::about(said)) {
        Some(room) => match room.music_note(&crate::models_folder()).await {
            Ok(note) => Some(note),
            Err(e) => {
                screen.note(&format!("Couldn't listen to the music: {e:#}"));
                None
            }
        },
        None => None,
    };
    if let Some(note) = music_note.as_ref().filter(|_| std::env::var_os("UKOO_TRACE").is_some()) {
        screen.note(&format!("trace: {note}"));
    }
    // Health, the law, money or danger: who should check the answer, or the emergency number first.
    let referral = referral::about(said).map(referral::note);
    let notes: Vec<String> = [
        referral,
        time,
        music_note,
        fresh,
        topic.as_ref().map(|topic| if handed { mind::handed(topic) } else { mind::opening(topic) }),
        unclear,
        heard.as_ref().map(|heard| heard.note.clone()),
        looked.as_ref().map(|looked| looked.note.clone()),
        seen.unsaid.take().filter(|_| looked.is_none()),
        riding,
        reading_on.map(|read| read.unwrap_or_else(|shut| shut)),
        read,
        document,
        coached,
        reminders,
        more_note,
        plan_note,
        counted.map(count::note),
        smaller_note,
        reported,
        report_riding,
        note.map(str::to_string),
    ]
    .into_iter()
    .flatten()
    .collect();
    let follows = heard.as_ref().is_some_and(|heard| heard.follows);
    if let Some(chatty::Topic::Reading(reading)) = &topic {
        seen.reading = Some(Raised::new(reading));
    }
    let offered = match &topic {
        Some(chatty::Topic::Unfinished(saved)) => Some(saved.title.clone()),
        _ => None,
    };
    if let Some(raised) = heard.and_then(|heard| heard.raised) {
        seen.reading = Some(raised);
    }
    let found = looked.and_then(|looked| looked.riding).map(|riding| {
        let found = riding.found().cloned();
        seen.reading = Some(riding);
        found
    });
    let found = found.flatten().filter(|_| !unasked);
    let smaller = smaller.map(|(doc, step, _)| (doc, step));
    Ok(Under { recall, notes, follows, offered, looked_up, found, planned: plan, smaller, carried })
}

/// What the coach makes of their words: an answer to a plan Fren just brought up, a change to one just set, the time
/// for a reminder asked without one, or a new plan. The note tells the Mind what was decided, so it says so.
fn coached(parts: Parts<'_>, seen: &mut Seen, nudged: Option<i64>, said: &str, now: &Zoned, conversation: i64) -> Result<Option<String>> {
    let Parts { store, screen, .. } = parts;
    let at = now.timestamp().as_second();
    let when = |time: &Zoned, deadline: bool| contract::when(time, now, deadline);
    if let Some(plan) = nudged.map(|id| store.plan(id)).transpose()?.flatten() {
        let note = match coach::answer(said, now) {
            Answer::Done => {
                store.close_plan(plan.id, State::Done, at)?;
                screen.note(&format!("Plan p{}: done.", plan.id));
                None
            }
            Answer::Later(time) => {
                store.move_plan(plan.id, time.timestamp().as_second())?;
                screen.note(&format!("Plan p{}: put off, now {}.", plan.id, when(&time, plan.deadline)));
                Some(contract::plan_moved(&when(&time, plan.deadline)))
            }
            Answer::No if plan.pushed => {
                store.close_plan(plan.id, State::Dropped, at)?;
                screen.note(&format!("Plan p{}: dropped after a second no.", plan.id));
                Some(contract::LET_GO.to_string())
            }
            Answer::No => {
                store.pushed(plan.id)?;
                Some(contract::PUSH_ONCE.to_string())
            }
            Answer::Drop => {
                store.close_plan(plan.id, State::Dropped, at)?;
                screen.note(&format!("Plan p{}: dropped.", plan.id));
                Some(contract::PLAN_DROPPED.to_string())
            }
            Answer::Other => None,
        };
        // Brought up and answered, it's no longer the plan just set.
        seen.table = None;
        return Ok(note);
    }
    let settled = |id: Option<i64>| -> Result<bool> {
        Ok(id.map(|id| store.plan(id)).transpose()?.flatten().is_some_and(|plan| !matches!(plan.state, State::Waiting | State::Raised)))
    };
    if let Some(table) = seen.table.take().filter(|table| table.still_on(at))
        && !settled(table.plan)?
    {
        match (table.plan, coach::correction(said, now)) {
            (Some(id), Some(Correction::Move(time))) => {
                store.move_plan(id, time.timestamp().as_second())?;
                screen.note(&format!("Plan p{id}: now {}.", when(&time, false)));
                seen.table = Some(Table { since: at, ..table });
                return Ok(Some(contract::plan_moved(&when(&time, false))));
            }
            (Some(id), Some(Correction::Drop)) => {
                store.forget_plan(id)?;
                screen.note(&format!("Plan p{id}: forgotten."));
                return Ok(Some(contract::PLAN_DROPPED.to_string()));
            }
            // The time for a reminder they asked for without one.
            (None, Some(Correction::Move(time))) => {
                let plan = NewPlan {
                    conversation,
                    said: &table.said,
                    asked: true,
                    due_at: time.timestamp().as_second(),
                    deadline: false,
                    now: at,
                };
                let id = store.add_plan(&plan)?;
                screen.note(&format!("Plan p{id}: {}, as asked.", when(&time, false)));
                seen.table = Some(Table { plan: Some(id), said: table.said, since: at });
                return Ok(Some(contract::plan_set(&when(&time, false), true)));
            }
            (None, Some(Correction::Drop)) => return Ok(None),
            (_, None) => seen.table = Some(table),
        }
    }
    Ok(match coach::catch(said, now) {
        Some(Caught::Plan { at: time, asked, by }) => {
            let id = store.add_plan(&NewPlan { conversation, said, asked, due_at: time.timestamp().as_second(), deadline: by, now: at })?;
            let how = if asked { "as asked" } else { "said in passing" };
            screen.note(&format!("Plan p{id}: {}, {how}. \"No, 7\" moves it and \"forget that\" drops it.", when(&time, by)));
            seen.table = Some(Table { plan: Some(id), said: said.to_string(), since: at });
            Some(contract::plan_set(&when(&time, by), asked))
        }
        Some(Caught::NoTime { repeats }) => {
            if !repeats && let Some(plan) = set_already(store, said)? {
                let due = due(&plan, now)?;
                screen.note(&format!("Plan p{}: set already, {}.", plan.id, when(&due, plan.deadline)));
                let note = contract::already_set(&when(&due, plan.deadline), &plan.said);
                seen.table = Some(Table { plan: Some(plan.id), said: plan.said, since: at });
                return Ok(Some(note));
            }
            seen.table = Some(Table { plan: None, said: said.to_string(), since: at });
            Some(if repeats { contract::ONCE_ONLY } else { contract::ASK_WHEN }.to_string())
        }
        None => None,
    })
}

/// A reminder still to come that what they ask to be reminded of is already in.
fn set_already(store: &Store, said: &str) -> Result<Option<Plan>> {
    let Some(asked) = coach::reminded_of(said) else { return Ok(None) };
    Ok(store.waiting_plans()?.into_iter().find(|plan| ukoo_core::text::adds_nothing(&asked, &plan.said)))
}

// As many reminders as the note lists, the soonest.
const MOST_REMINDERS: usize = 5;

/// The note of the reminders set.
fn reminders_note(store: &Store, now: &Zoned) -> Result<String> {
    let set = store
        .waiting_plans()?
        .into_iter()
        .take(MOST_REMINDERS)
        .map(|plan| Ok((contract::when(&due(&plan, now)?, now, plan.deadline), plan.said)))
        .collect::<Result<Vec<_>>>()?;
    Ok(contract::reminders_set(&set))
}

/// When a plan is due, on this clock.
fn due(plan: &Plan, now: &Zoned) -> Result<Zoned> {
    Ok(jiff::Timestamp::from_second(plan.due_at)?.to_zoned(now.time_zone().clone()))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use jiff::Zoned;
    use ukoo_core::Message;
    use ukoo_core::contract::{self, Abilities, Body, MODEL, message};
    use ukoo_core::{smaller, steps, text};

    use crate::mind::Mind;
    use crate::mind::llama::Client;

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored goes_deeper_when_asked --nocapture: asked for more just after
    /// a short answer, each line three times without the note and three times with it, as Fren sends it now: how long the
    /// replies are, and how many say again a sentence of the answer before. Once, "I need more details about that." got
    /// the small Mind's short answer again.
    #[tokio::test]
    #[ignore]
    async fn goes_deeper_when_asked() {
        let quantum = (
            "Can you talk to me about quantum computers?",
            "Quantum computers use qubits, which can be both 0 and 1 at the same time, unlike regular computers. This allows \
             them to process vast amounts of data simultaneously.",
        );
        let drones = (
            "How do drones stay in the air?",
            "Spinning rotors push air down, and the air pushes the drone up. Change one rotor's speed and it tilts and moves.",
        );
        let holes = (
            "What's a black hole?",
            "A place where gravity is so strong that nothing, not even light, gets out. They form when huge stars collapse.",
        );
        let asks = [
            (quantum, "I need more details about that."),
            (quantum, "You don't have to be brief. Explain it in depth, I'm listening."),
            (drones, "Tell me more, go deeper."),
            (holes, "Explain that properly, take your time."),
        ];
        for said in ["Just finished lunch.", "I'm tired.", "Haha, nice one."] {
            assert!(!contract::wants_more(said), "small talk gets no note: {said}");
        }
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let (mut words, mut again) = ([Vec::new(), Vec::new()], [0, 0]);
        for ((asked, answered), said) in asks {
            assert!(contract::wants_more(said), "{said}");
            let history = [
                Message::system(system.clone()),
                Message::user(message(asked, &[], None)),
                Message::assistant(serde_json::json!({ "say": answered, "do": [] }).to_string()),
            ];
            for (i, note) in [None, Some(contract::MORE_NOTE)].into_iter().enumerate() {
                let mut counts = Vec::new();
                for _ in 0..3 {
                    let mut messages = history.to_vec();
                    messages.push(Message::user(message(said, &[], note)));
                    let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                    let repeats = says_again(&say, answered);
                    again[i] += usize::from(repeats);
                    counts.push(say.split_whitespace().count());
                    println!(
                        "  {said:?}{}: {} words{} | {say}",
                        ["", " + note"][i],
                        counts.last().unwrap(),
                        ["", ", says again"][usize::from(repeats)]
                    );
                }
                words[i].extend(counts);
            }
        }
        for (i, name) in ["without the note", "with the note"].into_iter().enumerate() {
            words[i].sort_unstable();
            println!(
                "{model} {name}: {} words a reply (median), {} of {} say again a sentence of the answer before",
                words[i][words[i].len() / 2],
                again[i],
                words[i].len()
            );
        }
    }

    /// Talks that end on an ask for a plan: each thing they said and Fren's answer, then the ask.
    const PLAN_ASKS: [(&[(&str, &str)], &str); 7] = [
        (
            &[(
                "I want to build software for a self-driving car, and test it in a simulator first.",
                "Smart order: crashes in a simulator are free. CARLA gives you roads, traffic and weather to test against.",
            )],
            "Can you create a plan for me so we can work through it step by step?",
        ),
        (
            &[("I'm starting guitar from zero.", "Your fingertips will hurt for two weeks, then they won't. Everyone quits in week two.")],
            "Make me a plan with milestones for the next three months.",
        ),
        (
            &[(
                "I signed up for a half marathon in April.",
                "Five months is enough if you build up slowly. Most first-timers get hurt doing too much in the first month.",
            )],
            "Give me a training roadmap.",
        ),
        (
            &[
                (
                    "I want to open a small bakery.",
                    "Start smaller than a shop: a market stall tells you what sells before you sign a lease.",
                ),
                (
                    "So can you help me create a project plan and timeline for it?",
                    "Absolutely, I can help you create a project plan with timelines and milestones.",
                ),
            ],
            "Okay, please do.",
        ),
        (
            &[("I'm moving to Berlin next year for work.", "Good city to be broke in, terrible city to find a flat in.")],
            "Break it down into steps for me.",
        ),
        // A board or a screen that isn't somewhere to draw.
        (&[], "Make me a plan to get ready for the board meeting on 10 December."),
        (&[], "Make me a plan to cut down my screen time."),
    ];

    /// What the Mind reads before a talk's ask: the system prompt, then each thing they said and Fren's answer.
    fn talked(system: &str, before: &[(&str, &str)]) -> Vec<Message> {
        let mut history = vec![Message::system(system.to_string())];
        for (theirs, say) in before {
            history.push(Message::user(message(theirs, &[], None)));
            history.push(Message::assistant(serde_json::json!({ "say": say, "do": [] }).to_string()));
        }
        history
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored makes_the_plan_when_asked --nocapture: asked to lay out a
    /// plan, each ask three times without the note and three times with it, as Fren sends it now: how many replies lay
    /// out four steps or more, how many ask something instead, how many stop at "Here's the plan:", and how long they
    /// are. Once, asked three times, the small Mind said it could and never wrote one.
    #[tokio::test]
    #[ignore]
    async fn makes_the_plan_when_asked() {
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let (mut words, mut laid_out, mut asked_instead, mut stopped) = ([Vec::new(), Vec::new()], [0, 0], [0, 0], [0, 0]);
        for (before, said) in PLAN_ASKS {
            let last = before.last().map_or("", |(_, say)| *say);
            assert!(steps::asked(said, last), "{said}");
            let history = talked(&system, before);
            for (i, note) in [None, Some(steps::NOTE)].into_iter().enumerate() {
                for _ in 0..3 {
                    let mut messages = history.clone();
                    messages.push(Message::user(message(said, &[], note)));
                    let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                    let (count, asks) = (steps::steps(&say), say.contains('?'));
                    laid_out[i] += usize::from(count >= 4);
                    asked_instead[i] += usize::from(count < 4 && asks);
                    stopped[i] += usize::from(count == 0 && say.trim_end().ends_with(':'));
                    words[i].push(say.split_whitespace().count());
                    println!("  {said:?}{}: {count} steps, {} words | {say}", ["", " + note"][i], words[i].last().unwrap());
                }
            }
        }
        for (i, name) in ["without the note", "with the note"].into_iter().enumerate() {
            words[i].sort_unstable();
            println!(
                "{model} {name}: {} of {} lay out four steps or more, {} ask something instead, {} stop at a colon, {} words a \
                 reply (median)",
                laid_out[i],
                words[i].len(),
                asked_instead[i],
                stopped[i],
                words[i][words[i].len() / 2]
            );
        }
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored names_each_plan --nocapture: a plan laid out for each talk
    /// above, and for two whose subject came turns before the ask, three times each as Fren writes it, then titled in a
    /// request of its own: how many titles name what the plan is for, and how long titling takes. Cut from the words
    /// before step 1, a talk's plan, opened "Here's a plan:", was titled "Plan".
    #[tokio::test]
    #[ignore]
    async fn names_each_plan() {
        let earlier: [(&[(&str, &str)], &str); 2] = [
            (
                &[(
                    "Look up a DIY tech project I could try.",
                    "You could build a DIY Tesla coil: a few parts, and it throws sparks you can see.",
                )],
                "Is it cheap? How much do I need to know? Can you just make a plan for how I'd get that done?",
            ),
            (
                &[
                    ("I've been thinking about starting a podcast.", "About what? A podcast lives or dies on one clear topic."),
                    (
                        "Football tactics, for people who watch but don't get them.",
                        "Good niche: plenty of fans watch every week without knowing why a team presses.",
                    ),
                ],
                "Alright, make me a plan.",
            ),
        ];
        // What each talk's plan is for: a title naming it holds one of these.
        let subjects: [&[&str]; 9] = [
            &["self-driving", "autonomous", "car", "driving"],
            &["guitar"],
            &["marathon", "running", "race"],
            &["bakery", "baking"],
            &["berlin", "move", "moving", "relocat"],
            &["board", "meeting"],
            &["screen"],
            &["tesla", "coil"],
            &["podcast"],
        ];
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let (mut plans, mut titled, mut named, mut words, mut took) = (0, 0, 0, Vec::new(), Vec::new());
        for ((before, said), subject) in PLAN_ASKS.into_iter().chain(earlier).zip(subjects) {
            let last = before.last().map_or("", |(_, say)| *say);
            assert!(steps::asked(said, last), "{said}");
            let history = talked(&system, before);
            let names = |title: &str| subject.iter().any(|word| title.to_lowercase().contains(word));
            for _ in 0..3 {
                let mut messages = history.clone();
                messages.push(Message::user(message(said, &[], Some(steps::NOTE))));
                let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                if steps::laid_out(&say).is_none() {
                    println!("  {said:?}: not laid out | {say}");
                    continue;
                }
                let started = Instant::now();
                let written = mind.title(&llama, &steps::title_talk(&contract::history(&history), said, &say)).await.unwrap();
                took.push(started.elapsed());
                let title = written.as_deref().and_then(steps::title);
                plans += 1;
                titled += usize::from(title.is_some());
                named += usize::from(title.as_deref().is_some_and(names));
                words.extend(title.as_deref().map(|title| title.split_whitespace().count()));
                println!("  {said:?}: {written:?} -> {title:?} | {say}");
            }
        }
        words.sort_unstable();
        took.sort_unstable();
        println!(
            "{model}: {plans} plans laid out; {titled} titled, {named} by what they're for; {} words a title, {} ms to write one \
             (median)",
            words.get(words.len() / 2).copied().unwrap_or_default(),
            took.get(took.len() / 2).map_or(0, |took| took.as_millis())
        );
        assert!(named * 10 >= plans * 9, "too few plans titled by what they're for: {named} of {plans}");
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored breaks_a_step_down_when_asked --nocapture: asked for smaller
    /// steps for a step of a plan it just laid out, by number, "stuck on", a tap's line and "the next one", each three
    /// times without the note and three times with it: how many replies lay out three smaller steps or more, how many
    /// stop at a colon, and how long they are.
    #[tokio::test]
    #[ignore]
    async fn breaks_a_step_down_when_asked() {
        let plan = "Learning guitar from zero: 1. Buy a basic guitar and learn the names of the strings by the end of next week. \
                    2. Practice the C, G and D chords for 15 minutes daily. 3. Learn a few basic songs with those chords by \
                    month one. 4. Practice scales to build finger strength. 5. Play a song for a friend by the end of month three.";
        let steps: Vec<String> = steps::laid_out(plan).unwrap().steps;
        let asks = [
            "How do I do the second one?",
            "I'm stuck on step 3, can you break it down?",
            "Break down step 2: Practice the C, G and D chords for 15 minutes daily.",
            "Walk me through the next one.",
        ];
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let history = vec![
            Message::system(system),
            Message::user(message("I'm learning guitar from zero. Make me a plan for the next three months.", &[], Some(steps::NOTE))),
            Message::assistant(serde_json::json!({ "say": plan, "do": [] }).to_string()),
        ];
        let (mut words, mut laid_out, mut stopped) = ([Vec::new(), Vec::new()], [0, 0], [0, 0]);
        for said in asks {
            let step = smaller::asked(said, &steps, Some(1)).unwrap_or_else(|| panic!("{said}"));
            let note = smaller::note(&steps::when(&steps[step - 1]).0);
            for (i, note) in [None, Some(note.as_str())].into_iter().enumerate() {
                for _ in 0..3 {
                    let mut messages = history.clone();
                    messages.push(Message::user(message(said, &[], note)));
                    let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                    let count = steps::steps(&say);
                    laid_out[i] += usize::from(count >= 3);
                    stopped[i] += usize::from(count == 0 && say.trim_end().ends_with(':'));
                    words[i].push(say.split_whitespace().count());
                    println!("  {said:?} (step {step}){}: {count} steps | {say}", ["", " + note"][i]);
                }
            }
        }
        for (i, name) in ["without the note", "with the note"].into_iter().enumerate() {
            words[i].sort_unstable();
            println!(
                "{model} {name}: {} of {} lay out three smaller steps or more, {} stop at a colon, {} words a reply (median)",
                laid_out[i],
                words[i].len(),
                stopped[i],
                words[i][words[i].len() / 2]
            );
        }
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored keeps_its_list --nocapture: asked about a step of a plan Fren
    /// laid out nine turns before, each ask three times with the history cut as it was (the plan gone) and as
    /// `contract::history` gives it now: how many replies name the right step. Once, asked what was next on its own list,
    /// Fren named a topic that wasn't on it.
    #[tokio::test]
    #[ignore]
    async fn keeps_its_list() {
        let plan = "For the bakery: 1. Bake three test recipes at home this week. 2. Price each one against two bakeries nearby \
                    by Friday. 3. Book a stall at the Saturday farmers' market by the end of the month. 4. Sell there for four \
                    weekends and count what goes. 5. Keep the two best sellers and drop the rest in week six. 6. Look for a \
                    small shop once the weekends pay for themselves.";
        let talk = [
            ("Did you watch the match last night?", "I didn't, but a draw away from home is about right for them."),
            ("My sister is coming to visit on Sunday.", "Do something she'd never do at home, then. Sundays vanish otherwise."),
            ("It's been raining all week here.", "Good week for baking, then. Rain sells bread."),
            ("I finally fixed the kitchen tap.", "Washer or the whole cartridge? The washer is the usual culprit."),
            ("The washer, it took ten minutes.", "Ten minutes and no plumber's bill. That's a good evening."),
            ("I'm thinking of getting a cat.", "Cats suit people who are out all day; they pretend they didn't notice."),
            ("My neighbour has two already.", "Then you'll find out quickly which one thinks your garden is theirs."),
            ("I had chapati for lunch.", "Chapati beats bread most days, and I say that as your bakery adviser."),
            ("Work was slow today.", "Slow days are when the boring jobs get done."),
        ];
        let asks: [(&str, &[&str]); 3] = [
            ("What was step 3 again?", &["farmers", "saturday", "book"]),
            ("What comes after step 4?", &["best seller", "best-seller", "bestseller", "two best", "drop the rest"]),
            ("Remind me what step 2 was.", &["price", "pricing", "bakeries"]),
        ];
        let reply = |say: &str| Message::assistant(serde_json::json!({ "say": say, "do": [] }).to_string());
        let mut said = vec![Message::user(message("Make me a plan for my bakery.", &[], None)), reply(plan)];
        for (theirs, say) in talk {
            said.extend([Message::user(message(theirs, &[], None)), reply(say)]);
        }
        let cut = contract::history_start(&said);
        assert!(cut > 1 && steps::lists_steps(&contract::history(&said)[0]), "the plan has dropped out, and is put back");
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let mut named = [0, 0];
        for (i, history) in [said[cut..].to_vec(), contract::history(&said)].into_iter().enumerate() {
            for (ask, step) in asks {
                for _ in 0..3 {
                    let mut messages = vec![Message::system(system.clone())];
                    messages.extend(history.iter().cloned());
                    messages.push(Message::user(message(ask, &[], None)));
                    let say = mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say;
                    let right = text::says_any(&say, step);
                    named[i] += usize::from(right);
                    println!("  {ask:?}{}: {} | {say}", ["", " (kept)"][i], ["wrong", "right"][usize::from(right)]);
                }
            }
        }
        for (i, name) in ["as it was cut", "with the plan kept"].into_iter().enumerate() {
            println!("{model} {name}: the right step {} of {}", named[i], asks.len() * 3);
        }
    }

    /// Whether a reply says again a sentence of the answer before it.
    fn says_again(say: &str, before: &str) -> bool {
        let sentences = |text: &str| -> Vec<String> {
            text.split_inclusive(['.', '!', '?']).map(str::trim).filter(|sentence| !sentence.is_empty()).map(str::to_string).collect()
        };
        let before = sentences(before);
        sentences(say).iter().any(|sentence| before.iter().any(|earlier| text::same(sentence, earlier)))
    }
}
