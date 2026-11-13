//! One turn: recall, the Mind's reply as it's spoken, its checks, and the skills it carries out.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Result;
use jiff::{Timestamp, Zoned};
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract;
use ukoo_core::flourish::{self, Directions, Flourish, Flourishes};
use ukoo_core::manners::{
    JUMPED_IN_WITHIN, NoRepeat, NoSecondQuestion, REPEAT_WITHIN, asked_in_a_row, cut_short, jumped_in, last_said, said_in, sentences,
};
use ukoo_core::research::{Raised, promises_news};
use ukoo_core::skills::{ShowKind, Skill, Switch, THE_CAMP, asks_a_question, asks_for_a_sketch, moves, nowhere, tidy_sketch};
use ukoo_protocol::{Card, Shows, ToClient};

use crate::audio::clauses::Clauses;
use crate::audio::mouth::Mouth;
use crate::body::eyes;
use crate::body::guardian::{self, Claim};
use crate::body::page;
use crate::memory::plans::{NewPlan, State};
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::memory::upkeep::{self, Ruled};
use crate::memory::{recall, research, speech};
use crate::mind::{self, Reply};
use crate::talk::act::{self, Effects};
use crate::talk::chat::{Chose, Parts, Said, Seen, Started, VOICE_SPEED, remembered};
use crate::talk::chatty;
use crate::talk::coach::{self, Answer, Caught, Correction, Table};
use crate::talk::quiet::opening_topic;
use crate::talk::screen::{Screen, clock};

// What Fren says when it said it would do something and, asked again, still wouldn't.
const NOT_DOING: &str = "Actually, I'm not doing that.";

/// One exchange: `said` is what the person said, and `line` the line Fren started that this answers, if any.
pub(super) async fn take_turn(parts: Parts<'_>, seen: &mut Seen, said: &Said, line: Option<Started>, chatty: bool) -> Result<Chose> {
    let Parts { store, ollama, mind, rover, eyes, mouth, embedder, screen, trace, .. } = parts;
    let (start, sound, unsure, said) = (said.start, said.sound.as_deref(), &said.unsure, said.text.trim());
    let nudged = line.as_ref().and_then(|line| line.plan);
    let now = Zoned::now();
    let at = now.timestamp().as_second();
    let (conversation, opens, since_last) = match store.open_conversation()? {
        Some(open) if at - open.last_turn_at < CONVERSATION_GAP => (open.id, false, at - open.last_turn_at),
        open => {
            // A conversation that went quiet while upkeep was interrupted gets summarized at the next quiet spell.
            if let Some(open) = open {
                store.end_conversation(open.id)?;
            }
            (store.start_conversation(line.as_ref().map_or(at, |line| line.at))?, line.is_none(), i64::MAX)
        }
    };
    // After a restart the history is rebuilt from memory: a reread once, then reused again.
    if seen.conversation != Some(conversation) {
        *seen = remembered(store, conversation, screen)?;
    }
    // Turns carried over from a talk under 2 hours ago mean it's still going: only a real break gets an opening.
    let opens = opens && seen.messages.is_empty();
    // Fren jumped in while they were still going, and they went on: its stub goes, and the Mind gets what they said
    // before and now as one turn. Memory keeps both pieces as they came.
    let earlier = if line.is_none() && since_last <= JUMPED_IN_WITHIN && jumped_in(&seen.messages) {
        store.cut_last_reply(conversation, None)?;
        seen.messages.truncate(seen.messages.len() - 2);
        screen.note("Jumped in too soon: taking what you said before and now as one turn.");
        store.turns(conversation)?.into_iter().rev().find(|turn| turn.speaker == Speaker::Person).map(|turn| turn.text)
    } else {
        None
    };
    if let Some(line) = line {
        store.add_turn(conversation, line.at, Speaker::Ukoo, &line.text, None)?;
        seen.messages.push(Message::assistant(json!({ "say": line.text, "do": [] }).to_string()));
    }
    let turn = store.add_turn(conversation, at, Speaker::Person, said, None)?;
    if let Some(sound) = sound
        && let Err(e) = speech::keep(store, conversation, turn, sound)
    {
        screen.note(&format!("What you said wasn't kept as sound: {e:#}"));
    }
    // Asked to say it again, it does, word for word: left to the Mind, "What did you say?" got a new reply.
    if earlier.is_none()
        && since_last <= REPEAT_WITHIN
        && chatty::asks_to_repeat(said)
        && let Some(last) = last_said(&seen.messages)
    {
        say_line(parts, &last, false);
        store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &last, None)?;
        seen.messages.push(Message::user(contract::message(said, &[], None)));
        seen.messages.push(Message::assistant(json!({ "say": last, "do": [] }).to_string()));
        read_ahead(parts, seen, &now)?;
        return Ok(Chose { asked: last.trim_end().ends_with('?'), ..Chose::default() });
    }
    let whole = earlier.map(|earlier| format!("{earlier} {said}"));
    let said = whole.as_deref().unwrap_or(said);

    let in_history = contract::remembered_in(&seen.messages[contract::history_start(&seen.messages)..]);
    let request = recall::Request { current: Some(conversation), in_history: &in_history, ..recall::Request::new(said) };
    let recall = recall::recall(store, ollama, embedder, &request, &now).await?;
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
    let opening =
        opens && chatty::is_hello(said) && store.last_conversation(Some(conversation))?.is_some() && !store.rules_for_today(at)?;
    let topic = if opening { opening_topic(store, &now)? } else { None };
    if let Some(topic) = topic.as_ref().filter(|_| std::env::var_os("UKOO_TRACE").is_some()) {
        screen.note(&format!("trace: opening on \"{}\"", topic.text()));
    }
    // What Whisper wasn't sure of: the Mind checks a word that matters, the way a person says "Sorry, Wanjeku?".
    if !unsure.is_empty() {
        screen.note(&format!("unsure of: {}", unsure.join(", ")));
    }
    let unclear = contract::unsure(said, unsure);
    let coached = coached(parts, seen, nudged, said, &now, conversation)?;
    let asked_last = asked_in_a_row(&seen.messages) > 0;
    // When to ask back, or only keep them going, is the engine's call: left to the talk rules, it asked far less often
    // than the reference speaker and never only kept them going. An opening, a check of a word or a plan said back is enough already.
    // A topic to follow or drop, or "anything new?", is the engine's to catch: the Mind has no skill for it.
    let heard = if topic.is_some() { None } else { research::heard(store, said, seen.reading.as_ref(), at)? };
    if let Some(done) = heard.as_ref().and_then(|heard| heard.done.as_deref()) {
        screen.note(done);
    }
    // A story Fren told stays with the next turns, so "tell me more" gets the note instead of a guess.
    let riding = if topic.is_none() && heard.is_none() { seen.reading.as_mut().and_then(Raised::this_turn) } else { None };
    let note = (topic.is_none() && unclear.is_none() && heard.is_none() && coached.is_none())
        .then(|| chatty::note(chatty, &seen.messages, said))
        .flatten();
    let time = contract::about_time(said).then(|| contract::time_note(&now));
    let notes: Vec<String> = [
        time,
        fresh,
        topic.as_ref().map(mind::opening),
        unclear,
        heard.as_ref().map(|heard| heard.note.clone()),
        riding,
        coached,
        note.map(str::to_string),
    ]
    .into_iter()
    .flatten()
    .collect();
    let follows = heard.as_ref().is_some_and(|heard| heard.follows);
    if let Some(chatty::Topic::Reading(reading)) = &topic {
        seen.reading = Some(Raised::new(reading));
    }
    if let Some(raised) = heard.and_then(|heard| heard.raised) {
        seen.reading = Some(raised);
    }
    let asked = Message::user(contract::message(said, &recall.lines, (!notes.is_empty()).then(|| notes.join("\n")).as_deref()));
    let kept = Message::user(contract::message(said, &recall.lines, None));
    let mut messages =
        vec![Message::system(mind.contract.system_prompt(&now, &store.preferences(contract::MOST_PREFERENCES)?, &upkeep::profile(store)?))];
    let from = contract::history_start(&seen.messages);
    seen.read_from = Some(from);
    messages.extend_from_slice(&seen.messages[from..]);
    messages.push(asked);

    // Chatty mode asks back the way the reference speaker does, a question straight after a question included.
    let guarded = asked_last && !chatty;
    if let Some(mouth) = mouth {
        mouth.mark();
    }
    screen.ukoo();
    seen.flourishes.reply();
    let (mut asking, mut repeating) = (NoSecondQuestion::new(guarded), NoRepeat::new(said_in(&seen.messages)));
    let Some((mut reply, played)) = speak(parts, &messages, start, &mut asking, &mut repeating, &mut seen.flourishes).await? else {
        return talked_over(parts, seen, conversation, kept, &[]);
    };
    screen.end_reply();
    // A laugh or a sigh that didn't play is taken out of what the Mind sees next, so it isn't copied.
    let unplayed = played.is_none() && flourish::words(&reply.say).trim() != reply.say.trim();
    as_spoken(&mut reply, &asking, &repeating, played, screen);
    if !follows && promises_news(&reply.say) {
        screen.note("Fren said it would keep you posted, but nothing was set to follow: say \"keep me posted on …\", or `ukoo research follow <topic>`.");
    }

    let mut changed = keep_its_word(parts, &messages, &mut reply, start).await?;

    // Asked to look, it takes a photo and answers again from what it saw.
    let mut looked = None;
    if let Some(eyes) = eyes.filter(|_| reply.actions.iter().any(|skill| matches!(skill, Skill::Look { .. }))) {
        screen.looking(true);
        let look = eyes.look(ollama, said).await;
        screen.looking(false);
        let look = match look {
            Ok((look, photo)) => {
                screen.note(&format!(
                    "Saw in {:.1} s, {:.1} s of it taking the photo: {}",
                    (look.photo_took + look.note_took).as_secs_f64(),
                    look.photo_took.as_secs_f64(),
                    look.note
                ));
                // Asked for a picture of them, the Mind looks rather than show the camera's photo, so a look shows it too.
                screen.show(photo);
                Some(look)
            }
            Err(e) => {
                screen.note(&format!("Couldn't look: {e:#}"));
                None
            }
        };
        messages.push(Message::assistant(reply.raw.clone()));
        messages.push(Message::user(contract::after_looking(look.as_ref().map(|look| look.note.as_str()))));
        screen.ukoo();
        let mut answering = NoSecondQuestion::new(guarded);
        let mut answer_repeating = NoRepeat::new([said_in(&seen.messages), sentences(&reply.say)].concat());
        let Some((mut answer, answer_played)) =
            speak(parts, &messages, start, &mut answering, &mut answer_repeating, &mut seen.flourishes).await?
        else {
            return talked_over(parts, seen, conversation, kept, &reply.actions);
        };
        screen.end_reply();
        as_spoken(&mut answer, &answering, &answer_repeating, answer_played, screen);
        reply.say = format!("{} {}", reply.say.trim(), answer.say.trim()).trim().to_string();
        // One look a turn: another would see the same.
        reply.actions.extend(answer.actions.into_iter().filter(|skill| !matches!(skill, Skill::Look { .. })));
        reply.problem = reply.problem.or(answer.problem);
        reply.done = answer.done;
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        looked = look;
    }

    // Following a remembered preference, it turned chatty mode on at a "hi" and opened the microphone to a video in the
    // room, so "on" counts only when the words are about chatting. Memory keeps what really happened.
    let unasked = reply.actions.iter().any(|skill| matches!(skill, Skill::Chatty { mode: Switch::On })) && !chatty::about_chatting(said);
    let sees = eyes.is_some();
    changed |= check_moves(parts, &mut reply, sees);
    // Put on the face page, or said why not: memory keeps only what was shown.
    if let Some(Skill::Show { kind, query }) = reply.actions.iter().find(|skill| matches!(skill, Skill::Show { .. })).cloned() {
        match show(parts, kind, query.as_deref()).await {
            Ok(what) => screen.note(&format!("Showing {what}.")),
            Err(why) => {
                say_after(parts, &why);
                reply.say = format!("{} {why}", reply.say.trim());
                reply.actions.retain(|skill| !matches!(skill, Skill::Show { .. }));
                changed = true;
            }
        }
    }
    if let Some(at) = reply.actions.iter().position(|skill| matches!(skill, Skill::Sketch { .. })) {
        changed |= sketch(parts, &mut reply, at, asks_for_a_sketch(said, last_said(&seen.messages).as_deref()));
    }
    let raw = if unasked || asking.dropped || repeating.dropped || changed || unplayed {
        if unasked {
            reply.actions.retain(|skill| !matches!(skill, Skill::Chatty { .. }));
            screen.note("Chatty mode stays off until you ask for it.");
        }
        json!({ "say": reply.say, "do": reply.actions }).to_string()
    } else {
        reply.raw.clone()
    };
    let actions = (!reply.actions.is_empty()).then(|| serde_json::to_string(&reply.actions)).transpose()?;
    store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &reply.say, actions.as_deref())?;
    seen.messages.push(kept);
    seen.messages.push(Message::assistant(raw));
    if looked.is_some() {
        seen.look = looked;
    }
    store.mark_used(&recall.ids(), at)?;

    if let Some(problem) = &reply.problem {
        let read: Vec<String> = reply.actions.iter().map(ToString::to_string).collect();
        let read = if read.is_empty() { String::new() } else { format!("; its whole skills were still read: {}", read.join(", ")) };
        screen.note(&format!("The reply broke the contract: {problem}{read}"));
    }
    let question = reply.say.trim_end().ends_with('?');
    // By name only for the trace: a rule's words or a lookup's query stay in the memory.
    let skills: Vec<&str> = reply.actions.iter().map(|skill| skill.def().name).collect();
    let Effects { sleep, chatty, pace, rules, moves: to_do } = act::effects(reply.actions, sees);
    if let Some(mouth) = mouth {
        for speed in pace {
            let now = mouth.pace(speed);
            store.set_setting(VOICE_SPEED, &format!("{now:.1}"))?;
            screen.note(&format!("Speaking at {now:.1} of Kokoro's pace."));
        }
    }
    if !to_do.is_empty() {
        let chose: Vec<String> = to_do.iter().map(ToString::to_string).collect();
        match rover {
            Some(rover) => {
                screen.note(&format!("Doing: {}", chose.join(", ")));
                rover.run(to_do, start);
            }
            None => screen.note(&format!("No body is connected, so this didn't happen: {}", chose.join(", "))),
        }
    }
    let first_word = reply.first_word.map_or("—".to_string(), |t| format!("{:.2} s", t.as_secs_f64()));
    let read = match (reply.prompt_tokens, reply.prefill) {
        (Some(n), Some(t)) => format!("prompt {n} tokens, read in {:.2} s · ", t.as_secs_f64()),
        _ => String::new(),
    };
    let first_sound = match mouth {
        Some(mouth) => {
            // The first clause may still be on its way to the speaker.
            let deadline = Instant::now() + Duration::from_secs(3);
            while mouth.first_sound(start).is_none() && mouth.busy() && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            mouth.first_sound(start).map_or(" · first sound —".to_string(), |t| format!(" · first sound {:.2} s", t.as_secs_f64()))
        }
        None => String::new(),
    };
    screen.to_page(ToClient::Timing {
        recall_ms: recall.took.as_millis() as u64,
        first_word_ms: reply.first_word.map(|t| t.as_millis() as u64),
        first_sound_ms: mouth.and_then(|m| m.first_sound(start)).map(|t| t.as_millis() as u64),
        done_ms: reply.done.as_millis() as u64,
    });
    screen.note(&format!(
        "recall {} ms · {read}first word {first_word}{first_sound} · done {:.1} s",
        recall.took.as_millis(),
        reply.done.as_secs_f64(),
    ));
    let ms = |t: Option<Duration>| t.map(|t| t.as_millis() as u64);
    trace.turn(&json!({
        "at": at,
        "conversation": conversation,
        "heard": if sound.is_some() { "voice" } else { "typed" },
        "recall_ms": recall.took.as_millis() as u64,
        "recalled": recall.ids().iter().map(ToString::to_string).collect::<Vec<_>>(),
        "prompt_tokens": reply.prompt_tokens,
        "prefill_ms": ms(reply.prefill),
        "first_word_ms": ms(reply.first_word),
        "first_sound_ms": ms(mouth.and_then(|m| m.first_sound(start))),
        "done_ms": reply.done.as_millis() as u64,
        "skills": skills,
        "broke": reply.problem.is_some(),
    }));
    // Kept before the read-ahead, so the next reply's prompt already has them.
    for (rule, lasts) in rules {
        let told = upkeep::NewRule { text: &rule, lasts, said, conversation, now: &now };
        match upkeep::keep_rule(store, ollama, mind, embedder, told).await {
            Ok(Ruled::Kept { ends_at, replaced }) => {
                let until = ends_at.map_or("from now on".to_string(), |end| format!("until {}", clock(end)));
                let instead = if replaced { ", in place of an older rule" } else { "" };
                screen.note(&format!("Keeping to \"{rule}\" {until}{instead}."));
            }
            Ok(Ruled::Already) => screen.note(&format!("Already keeping to a rule like \"{rule}\".")),
            Err(e) => screen.note(&format!("The rule \"{rule}\" wasn't kept: {e:#}")),
        }
    }
    read_ahead(parts, seen, &now)?;
    Ok(Chose { sleep, chatty, asked: question })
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
            seen.table = Some(Table { plan: None, said: said.to_string(), since: at });
            Some(if repeats { contract::ONCE_ONLY } else { contract::ASK_WHEN }.to_string())
        }
        None => None,
    })
}

/// Streams a reply to the screen and the voice as it's written; none when someone talks over it. A laugh or a sigh it
/// opens with plays if `flourishes` allows; the one that played comes back with the reply.
async fn speak(
    parts: Parts<'_>,
    messages: &[Message],
    start: Instant,
    asking: &mut NoSecondQuestion,
    repeating: &mut NoRepeat,
    flourishes: &mut Flourishes,
) -> Result<Option<(Reply, Option<Flourish>)>> {
    let Parts { ollama, mind, mouth, screen, .. } = parts;
    let (mut clauses, mut directions, mut played) = (Clauses::default(), Directions::default(), None);
    let reply = mind.reply(ollama, messages, start, |piece| {
        let words = directions.push(piece, &mut |flourish| {
            let plays = flourishes.allow(Instant::now());
            if plays {
                played = Some(flourish);
            }
            plays
        });
        deliver(&repeating.push(&asking.push(&words)), screen, mouth, &mut clauses);
    });
    // Talked over mid-reply, the Mind stops writing: dropping the stream ends the request.
    let reply = match mouth {
        Some(mouth) => {
            let hushed = mouth.hushed();
            tokio::pin!(reply, hushed);
            tokio::select! {
                reply = &mut reply => reply?,
                () = &mut hushed => return Ok(None),
            }
        }
        None => reply.await?,
    };
    let mut rest = repeating.push(&asking.push(&directions.finish()));
    rest.push_str(&repeating.push(&asking.finish().unwrap_or_default()));
    rest.push_str(&repeating.finish().unwrap_or_default());
    deliver(&rest, screen, mouth, &mut clauses);
    if let (Some(mouth), Some(rest)) = (mouth, clauses.finish()) {
        mouth.say(&rest);
    }
    Ok(Some((reply, played)))
}

/// Words on their way to the screen and the voice. A laugh's or a sigh's mark plays its sound there, after the words
/// written before it, even mid-clause.
fn deliver(out: &str, screen: &Screen, mouth: Option<&Mouth>, clauses: &mut Clauses) {
    let mut rest = out;
    while !rest.is_empty() {
        let next = rest.char_indices().find_map(|(at, c)| Flourish::of_mark(c).map(|flourish| (at, c.len_utf8(), flourish)));
        let words = next.map_or(rest, |(at, _, _)| &rest[..at]);
        if !words.is_empty() {
            screen.piece(words);
            if let Some(mouth) = mouth {
                clauses.push(words).iter().for_each(|clause| mouth.say(clause));
            }
        }
        let Some((at, len, flourish)) = next else { break };
        screen.piece(flourish.shown());
        if let Some(mouth) = mouth {
            if let Some(before) = clauses.finish() {
                mouth.say(&before);
            }
            mouth.flourish(flourish);
        }
        rest = &rest[at + len..];
    }
}

/// Puts the sketch at `at` on the face page as its tidied words, which replace the Mind's so memory keeps what was drawn;
/// with too few ideas left, says so instead, and unasked, leaves it out. Whether the reply changed.
fn sketch(parts: Parts<'_>, reply: &mut Reply, at: usize, asked: bool) -> bool {
    if !asked {
        reply.actions.remove(at);
        parts.screen.note("Sketches wait until you ask for one.");
        return true;
    }
    let Skill::Sketch { topic, ideas } = &reply.actions[at] else {
        return false;
    };
    let Some((tidied_topic, tidied_ideas)) = tidy_sketch(topic, ideas) else {
        let why = "There isn't enough yet to sketch.";
        say_after(parts, why);
        reply.say = format!("{} {why}", reply.say.trim());
        reply.actions.remove(at);
        return true;
    };
    let changed = (&tidied_topic, &tidied_ideas) != (topic, ideas);
    let screen = parts.screen;
    if !screen.watched() {
        screen.note(&format!("Nothing has the face page open to show it on: {}", page::URL));
    }
    let caption = format!("{} ideas from this talk", tidied_ideas.len());
    let shows = Shows::Sketch { topic: tidied_topic.clone(), ideas: tidied_ideas.clone() };
    screen.show(Card { shows, title: "Sketch".into(), caption, source: None, link: None });
    screen.note(&format!("Sketching {tidied_topic}."));
    reply.actions[at] = Skill::Sketch { topic: tidied_topic, ideas: tidied_ideas };
    changed
}

/// Puts what a show asks for on the face page, and says what; Fren's words for why not, when it can't.
pub(super) async fn show(parts: Parts<'_>, kind: ShowKind, query: Option<&str>) -> Result<String, String> {
    let Parts { rover, eyes, lookups, screen, .. } = parts;
    let query = query.map(str::trim).filter(|query| !query.is_empty());
    let camp = |query: &str| query.to_lowercase().contains("camp") || THE_CAMP.contains(&query.to_lowercase().as_str());
    let looked_up = |found: anyhow::Result<Card>, failed: String| {
        found.map_err(|e| {
            screen.note(&format!("{failed} ({e:#})"));
            failed
        })
    };
    if query.is_some_and(asks_a_question) && kind != ShowKind::Camera {
        return Err("I can only show pictures and maps, not look things up.".into());
    }
    if kind == ShowKind::Map && rover.is_none() && query.is_some_and(nowhere) {
        return Err("I don't know where we are, so I can't put us on a map.".into());
    }
    let (card, what) = match (kind, query, rover) {
        (ShowKind::Camera, _, _) => match eyes {
            Some(eyes) => (looked_up(eyes.snapshot().await, "My camera didn't work.".into())?, "the camera's photo".to_string()),
            None => return Err("My camera's off.".into()),
        },
        (ShowKind::Map, None, Some(rover)) => (rover.camp(), "the camp".to_string()),
        (ShowKind::Map, Some(query), Some(rover)) if camp(query) => (rover.camp(), "the camp".to_string()),
        (ShowKind::Map, Some(query), _) => {
            (looked_up(lookups.place(query).await, format!("I couldn't find a map of {query}."))?, format!("a map of {query}"))
        }
        (ShowKind::Image, Some(query), _) => {
            (looked_up(lookups.picture(query).await, format!("I couldn't find a picture of {query}."))?, format!("a picture of {query}"))
        }
        (ShowKind::Map, None, None) => return Err("A map of where?".into()),
        (ShowKind::Image, None, _) => return Err("A picture of what?".into()),
    };
    if !screen.watched() {
        screen.note(&format!("Nothing has the face page open to show it on: {}", page::URL));
    }
    let places = matches!(card.shows, Shows::Places { .. });
    let shown = screen.show(card);
    // The rover moves on the camp's map until something else is shown, for two minutes at most.
    if places && let (Some(rover), Some(page)) = (rover, screen.page.clone()) {
        let (tracker, showing) = (rover.tracker(), screen.shown.clone());
        tokio::spawn(async move {
            for _ in 0..240 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if showing.load(Ordering::SeqCst) != shown {
                    break;
                }
                if let Some(pose) = tracker.now() {
                    page.send(ToClient::Pose(pose));
                }
            }
        });
    }
    Ok(what)
}

/// Said it would, and didn't: asked once more, so what it said happens, or it says it won't. Saying it's stopping is
/// enough, since stopping is always safe. Whether the reply changed.
async fn keep_its_word(parts: Parts<'_>, messages: &[Message], reply: &mut Reply, start: Instant) -> Result<bool> {
    let Parts { ollama, mind, rover, eyes, screen, .. } = parts;
    let checked: Vec<Claim> = [(Claim::Moving, rover.is_some()), (Claim::Stopping, rover.is_some()), (Claim::Looking, eyes.is_some())]
        .into_iter()
        .filter_map(|(claim, on)| on.then_some(claim))
        .collect();
    match guardian::unkept(&reply.say, &reply.actions, &mind.contract.places(), &checked) {
        Some(Claim::Stopping) => reply.actions.push(Skill::Stop {}),
        Some(claim) => {
            screen.note(&format!("Said it's {}, with nothing in \"do\": asking again.", claim.doing()));
            let mut again = messages.to_vec();
            again.push(Message::assistant(reply.raw.clone()));
            again.push(Message::user(contract::unkept(claim.doing())));
            let kept: Vec<Skill> =
                mind.reply(ollama, &again, start, |_| {}).await?.actions.into_iter().filter(|skill| claim.kept_by(skill)).collect();
            if kept.is_empty() {
                say_after(parts, NOT_DOING);
                reply.say = format!("{} {NOT_DOING}", reply.say.trim());
            } else {
                reply.actions.extend(kept);
            }
        }
        None => return Ok(false),
    }
    Ok(true)
}

/// What the body may do of what the reply chose, memory keeping only what happens: a move it asked about waits for the
/// answer ("Did you mean the red tent?"), and the Guardian refuses what isn't safe. Whether the reply changed.
fn check_moves(parts: Parts<'_>, reply: &mut Reply, sees: bool) -> bool {
    let Parts { mind, rover, screen, .. } = parts;
    let Some(rover) = rover else {
        return false;
    };
    let mut changed = false;
    if guardian::asks_about(&reply.say, &reply.actions, &mind.contract.places()) {
        let held: Vec<String> = reply.actions.iter().filter(|skill| Claim::Moving.kept_by(skill)).map(ToString::to_string).collect();
        screen.note(&format!("Asked about it, so this waits for the answer: {}", held.join(", ")));
        reply.actions.retain(|skill| !Claim::Moving.kept_by(skill));
        changed = true;
    }
    let moving: Vec<Skill> = reply.actions.iter().filter(|skill| moves(skill, sees)).cloned().collect();
    if !moving.is_empty()
        && let Err(refusal) = rover.check(&moving)
    {
        let refused: Vec<String> = moving.iter().map(ToString::to_string).collect();
        screen.note(&format!("The Guardian refused: {}", refused.join(", ")));
        say_after(parts, &refusal);
        reply.say = format!("{} {refusal}", reply.say.trim());
        reply.actions.retain(|skill| !moves(skill, sees));
        changed = true;
    }
    changed
}

/// A line the engine adds after the Mind's reply, spoken once the reply has been.
fn say_after(parts: Parts<'_>, text: &str) {
    let Parts { mouth, screen, .. } = parts;
    screen.ukoo();
    screen.piece(text);
    screen.end_reply();
    if let Some(mouth) = mouth {
        mouth.say(text);
    }
}

/// Memory keeps a reply as it was spoken: without a closing question or a sentence said before that were left off,
/// and with "(laughs)" or "(sighs)" only when one played.
fn as_spoken(reply: &mut Reply, asking: &NoSecondQuestion, repeating: &NoRepeat, played: Option<Flourish>, screen: &Screen) {
    reply.say = flourish::kept(&reply.say, played);
    if asking.dropped || repeating.dropped {
        reply.say = repeating.said.trim().to_string();
        if std::env::var_os("UKOO_TRACE").is_some() {
            let what = if repeating.dropped { "a sentence said before" } else { "a closing question, after one last time" };
            screen.note(&format!("trace: left off {what}"));
        }
    }
}

/// Talked over mid-reply: memory keeps what Fren got out, and what it did.
pub(super) fn talked_over(parts: Parts<'_>, seen: &mut Seen, conversation: i64, asked: Message, did: &[Skill]) -> Result<Chose> {
    let Parts { store, mouth, screen, .. } = parts;
    screen.end_reply();
    seen.messages.push(asked);
    let said = mouth.and_then(Mouth::cut_off).and_then(|said| cut_short(&said));
    if said.is_some() || !did.is_empty() {
        let actions = (!did.is_empty()).then(|| serde_json::to_string(did)).transpose()?;
        let said = said.unwrap_or_default();
        store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &said, actions.as_deref())?;
        seen.messages.push(Message::assistant(json!({ "say": said, "do": did }).to_string()));
    }
    screen.note("Stopped: you started talking.");
    Ok(Chose::default())
}

/// Says a line Fren started itself, on the screen and aloud.
pub(super) fn say_line(parts: Parts<'_>, text: &str, loud: bool) {
    let Parts { mouth, screen, .. } = parts;
    screen.ukoo();
    screen.piece(text);
    screen.end_reply();
    if let Some(mouth) = mouth {
        mouth.mark();
        if loud {
            mouth.say_loud(text);
        } else {
            mouth.say(text);
        }
    }
}

/// After a stop, memory keeps only what Fren actually said of its reply, so its next one knows where it was cut
/// off. False when there was nothing to fix.
pub(super) fn keep_what_was_said(store: &Store, seen: &mut Seen, mouth: &Mouth) -> Result<bool> {
    let (Some(said), Some(open)) = (mouth.cut_off(), store.open_conversation()?) else {
        return Ok(false);
    };
    let said = cut_short(&said);
    store.cut_last_reply(open.id, said.as_deref())?;
    if seen.conversation == Some(open.id) && seen.messages.last().is_some_and(|last| last.role == "assistant") {
        let last = &seen.messages.last().expect("checked above").content;
        let mut reply: Value = serde_json::from_str(last).unwrap_or_else(|_| json!({ "do": [] }));
        // What it did stays, as in memory.
        let did = reply["do"].as_array().is_some_and(|did| !did.is_empty());
        match (&said, did) {
            (None, false) => {
                seen.messages.pop();
            }
            (said, _) => {
                reply["say"] = json!(said.as_deref().unwrap_or(""));
                seen.messages.last_mut().expect("checked above").content = reply.to_string();
            }
        }
    }
    Ok(true)
}

/// When the next reply's history would start later than the one the Mind last read, Ollama would read the whole prompt
/// again then. It's read now instead, while they talk.
pub(super) fn read_ahead(parts: Parts<'_>, seen: &mut Seen, now: &Zoned) -> Result<()> {
    let from = contract::history_start(&seen.messages);
    if seen.read_from == Some(from) {
        return Ok(());
    }
    seen.read_from = Some(from);
    let Parts { store, ollama, mind, .. } = parts;
    let system = mind.contract.system_prompt(now, &store.preferences(contract::MOST_PREFERENCES)?, &upkeep::profile(store)?);
    let (model, messages, opts) = mind.read_ahead(system, &seen.messages[from..]);
    let ollama = ollama.clone();
    tokio::spawn(async move { ollama.chat(&model, &messages, &opts, |_| {}).await.ok() });
    Ok(())
}
