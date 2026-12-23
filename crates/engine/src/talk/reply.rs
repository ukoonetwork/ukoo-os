//! One turn: what goes with their words (`notes`), the Mind's reply as it's spoken, its checks, and the skills it carries out.

use std::time::{Duration, Instant};

use anyhow::Result;
use jiff::{Timestamp, Zoned};
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::{self, Body};
use ukoo_core::corrections;
use ukoo_core::crisis;
use ukoo_core::flourish::{self, Directions, Flourish, Flourishes};
use ukoo_core::guarded;
use ukoo_core::layout;
use ukoo_core::lookup;
use ukoo_core::manners::{
    JUMPED_IN_WITHIN, LeadsWith, NoCopy, NoEcho, NoRepeat, NoSecondQuestion, OnRepeat, OwnName, REPEAT_WITHIN, asked_in_a_row, cut_short,
    jumped_in, last_said, on_repeat, own_name, quiet_after, said_in, sentences, unanswered,
};
use ukoo_core::notice;
use ukoo_core::numbers::{self, Given, NoMadeUpNumber};
use ukoo_core::research::{Raised, promises_news};
use ukoo_core::skills::{Skill, Switch, moves, promised_show, unasked_show};
use ukoo_core::spelling;
use ukoo_core::steps::{self, Gist, NoGoneTimes, ON_SCREEN};
use ukoo_core::words::{self, Forget, How, Of};
use ukoo_protocol::ToClient;

use crate::audio::clauses::{Clauses, OnPage};
use crate::audio::mouth::Mouth;
use crate::body::guardian::{self, Claim, Misstated};
use crate::memory::speech;
use crate::memory::store::{CONVERSATION_GAP, Speaker, Store};
use crate::memory::upkeep::{self, Ruled};
use crate::memory::words as taught_words;
use crate::mind::Reply;
use crate::mind::budget::Budget;
use crate::talk::act::{self, Effects};
use crate::talk::chat::{Chose, Parts, Said, Seen, Started, VOICE_SPEED, profile, remembered};
use crate::talk::chatty::{self, OWNER_NAME};
use crate::talk::coach;
use crate::talk::docs;
use crate::talk::library;
use crate::talk::lookup::{self as looking, Looked, answer_note, look_up, promises_a_lookup, put_right};
use crate::talk::notes::{Under, Words, under_their_words};
use crate::talk::people;
use crate::talk::report;
use crate::talk::screen::{Screen, clock, paced};
use crate::talk::settings;
use crate::talk::shows;

// What Fren says when it said it would do something and, asked again, still wouldn't.
const NOT_DOING: &str = "Actually, I'm not doing that.";
// Said in place of a map or a picture they didn't ask to see; a yes to it asks for one.
const WANT_TO_SEE: &str = "Want to see it?";

/// Said when asked to forget what was just said; kept nowhere.
const FORGOTTEN: &str = "Done: I've forgotten that.";
/// Said to a goodbye when the reply had nothing else in it.
pub(super) const SEE_YOU: &str = "Talk soon.";

/// One exchange: `said` is what the person said, and `line` the line Fren started that this answers, if any.
pub(super) async fn take_turn(parts: Parts<'_>, seen: &mut Seen, said: &Said, line: Option<Started>, chatty: bool) -> Result<Chose> {
    let Parts { store, llama, mind, rover, eyes, lookups, mouth, embedder, screen, trace, .. } = parts;
    // On a slow computer lines wait their turn behind the reply before, and the log has to show it.
    let (began, hearing, joined) = (said.start.elapsed(), said.took, said.joined);
    let (start, sound, unsure, by, owners, owner_known, said) =
        (said.start, said.sound.as_deref(), &said.unsure, said.by.clone(), said.owners, said.owner_known, said.text.trim());
    // Words they taught go back where Fren's hearing wrote them otherwise ("Surrey" for Zuri); typed words stay as typed.
    let taught = taught_words::taught(store)?;
    let heard_right = sound.is_some().then(|| words::put_back(said, &taught, &taught_words::everyday));
    let as_heard = said;
    let said = heard_right.as_deref().unwrap_or(said);
    // A taught word needs no checking: Fren knows how it's spelled.
    let still_unsure: Vec<String> = unsure
        .iter()
        .filter(|word| said.contains(word.as_str()) && !taught.iter().any(|known| known.word.eq_ignore_ascii_case(word)))
        .cloned()
        .collect();
    let unsure = &still_unsure;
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
        // A paused reading isn't the conversation's: "read" with a link starts none, so its first question often does. Nor
        // is a report still being written, or a line about one held for a wake. A document stays open across the break
        // only while the face page shows it; one opened by voice closes with its talk, and leaves the page's reader.
        if seen.desk.as_ref().is_some_and(|desk| !desk.on_page) {
            library::put_away(screen, seen);
        }
        let (aloud, reports, desk) = (seen.aloud.take(), std::mem::take(&mut seen.reports), seen.desk.take());
        *seen = remembered(store, conversation, screen)?;
        (seen.aloud, seen.reports, seen.desk) = (aloud, reports, desk);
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
    // A plan just set takes its own corrections ("No, 7"), and a line Fren started is what they're answering. Any other
    // "I meant…" redoes the ask, plan or not: within two minutes of a reminder, "I meant breakfast" wasn't.
    let moves_the_plan = seen.table.as_ref().is_some_and(|t| t.still_on(at)) && coach::correction(said, &now).is_some();
    let correcting = line.is_none() && earlier.is_none() && since_last <= REPEAT_WITHIN && !moves_the_plan;
    if let Some(line) = line {
        store.add_turn(conversation, line.at, Speaker::Ukoo, &line.text, None)?;
        seen.messages.push(Message::assistant(json!({ "say": line.text, "do": [] }).to_string()));
    }
    let turn = store.add_turn(conversation, at, Speaker::Person, said, None)?;
    let private = people::may_recall(sound.is_none(), owners, store.setting(people::GUARD)?.as_deref());
    if !private {
        store.mark_guest(turn)?;
    }
    let spoken = sound.is_some().then_some(said);
    if let Some(sound) = sound
        && let Err(e) = speech::keep(store, conversation, turn, sound)
    {
        screen.note(&format!("What you said wasn't kept as sound: {e:#}"));
    }
    // Words of danger to themselves, or "Are you human?", get the engine's own answer, never the Mind's.
    if crisis::in_crisis(said) {
        return said_for_them(parts, seen, said, &crisis::reply(now.time_zone().iana_name()), conversation, &now);
    }
    if notice::asks_its_name(said) {
        return said_for_them(parts, seen, said, notice::ITS_NAME, conversation, &now);
    }
    if notice::asks_if_human(said) {
        store.set_setting(notice::SAID_AT, &at.to_string())?;
        return said_for_them(parts, seen, said, notice::NOT_HUMAN, conversation, &now);
    }
    if notice::asks_what_it_is(said) {
        store.set_setting(notice::SAID_AT, &at.to_string())?;
        return said_for_them(parts, seen, said, notice::WHAT_IT_IS, conversation, &now);
    }
    // Secrets, sending anything anywhere, and from another voice the owner's details or a claim to own it: never the Mind's.
    if let Some(line) = guarded::answer(said, private, store.setting(OWNER_NAME)?.as_deref()) {
        return said_for_them(parts, seen, said, line, conversation, &now);
    }
    // "Forget what I just said", from anyone: the line before, its reply, the ask and their sound go.
    if words::forgets_what_was_said(said) {
        for gone in store.forget_said_before(conversation, turn)? {
            speech::forget_turn(store, conversation, gone)?;
        }
        if seen.messages.len() >= 2 && seen.messages.last().is_some_and(|last| last.role == "assistant") {
            seen.messages.truncate(seen.messages.len() - 2);
        }
        say_line(parts, FORGOTTEN, false);
        return Ok(Chose::default());
    }
    // Asked to say it again, it does, word for word: left to the Mind, "What did you say?" got a new reply.
    if earlier.is_none()
        && since_last <= REPEAT_WITHIN
        && chatty::asks_to_repeat(said)
        && let Some(last) = last_said(&seen.messages)
    {
        return said_for_them(parts, seen, said, &last, conversation, &now);
    }
    // An introduction, or a guest asking what Fren knows of them, gets the engine's answer, not the Mind's guesses.
    if let Some(who) = &by
        && let Some(line) = who.answer(said)
    {
        say_line(parts, &line, false);
        store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &line, None)?;
        let owner = store.setting(OWNER_NAME)?;
        seen.messages.push(Message::user(contract::message(&who.said(said, owner.as_deref()), &[], None)));
        seen.messages.push(Message::assistant(json!({ "say": line, "do": [] }).to_string()));
        (seen.in_company, seen.reads_ahead_as_company) = (true, true);
        read_ahead(parts, seen, &now)?;
        return Ok(Chose { asked: true, ..Chose::default() });
    }
    // Asked to say or spell something, it does just that: left to the Mind, "Say A" got a lesson on the alphabet.
    if earlier.is_none()
        && let Some(asked) = spelling::asked(said)
    {
        return said_for_them(parts, seen, said, &spelling::reply(&asked), conversation, &now);
    }
    // Asked to forget a word it was taught, it does; asked to forget a word it wasn't, it says so.
    if earlier.is_none()
        && let Some(forget) = words::forgets(said)
    {
        let named = match &forget {
            Forget::Word(word) | Forget::Name(word) => Some(word.clone()),
            Forget::Last => words::newest(&taught, at - words::LATELY).map(|known| known.word.clone()),
        };
        let gone = match &named {
            Some(word) => taught_words::forget(store, word)?,
            None => None,
        };
        let line = match (gone, forget) {
            (Some(gone), _) => {
                screen.note(&format!("Forgot the word {}.", gone.word));
                settings::words_changed(store, mouth, screen)?;
                Some(words::forgot(&gone.word))
            }
            (None, Forget::Word(word)) => Some(words::never_taught(&word)),
            (None, _) => None,
        };
        if let Some(line) = line {
            return said_for_them(parts, seen, said, &line, conversation, &now);
        }
    }
    // Taught how a word is said, its voice says it so from then on, and Fren says it back to check. Read as heard: put
    // back, "zoo-ree" sounds enough like Zuri to become it; the word they name is put back alone.
    if earlier.is_none()
        && let Some(mut lesson) = words::say_like(as_heard)
    {
        if sound.is_some()
            && let Of::Word(word) = &lesson.of
        {
            lesson.of = Of::Word(words::put_back(word, &taught, &taught_words::everyday));
        }
        let about = words::lately(&taught, at, last_said(&seen.messages).as_deref(), &taught_words::everyday);
        let just = words::newest(&taught, at - words::JUST_TAUGHT).map(|known| known.word.as_str());
        let owner = store.setting(OWNER_NAME)?;
        if let Some(word) = words::said_of(&lesson, owner.as_deref(), &about, just) {
            // Typed, the word they named is spelled as they mean it.
            if sound.is_none() && matches!(lesson.of, Of::Word(_)) {
                taught_words::learn(store, &word, How::Typed, None, at, &taught_words::everyday)?;
            }
            taught_words::learn_said(store, &word, &lesson.like, at)?;
            screen.note(&format!("Learned how to say {word}: {}.", lesson.like));
            settings::words_changed(store, mouth, screen)?;
            return said_for_them(parts, seen, said, &words::said_back(&word), conversation, &now);
        }
    }
    // A word typed, spelled or corrected is learned at once, with how Fren heard it before: their accent, a word at a time.
    let lessons = words::taught_in(said, sound.is_none(), &taught_words::everyday);
    if !lessons.is_empty() {
        let turns = store.turns(conversation)?;
        let before: Vec<&str> = turns.iter().rev().skip(1).take(4).map(|turn| turn.text.as_str()).collect();
        for (word, how) in &lessons {
            let heard = words::heard_as(word, &before, &taught_words::everyday);
            screen.note(&format!(
                "Learned the word {word}{}.",
                heard.as_deref().map_or(String::new(), |heard| format!(", heard before as {heard}"))
            ));
            taught_words::learn(store, word, *how, heard, at, &taught_words::everyday)?;
        }
        settings::words_changed(store, mouth, screen)?;
        // Spelled with little else, it's a lesson, and Fren says the spelling back the way a person would.
        if let Some(spelled) = spelling::heard(said).filter(|spelled| spelled.besides <= 2) {
            let line = words::got_it(&spelled.word, taught_words::taught(store)?.len());
            return said_for_them(parts, seen, said, &line, conversation, &now);
        }
    }
    // A change to the report being worked on is the engine's to make and to say: the Mind's words for it ran long.
    if earlier.is_none()
        && let Some(line) = report::edited(parts, seen, said, conversation)?
    {
        return said_for_them(parts, seen, said, &line, conversation, &now);
    }
    // What they ask of the Library is the engine's to do: a note, a quiz answered, a document opened by name.
    if earlier.is_none()
        && let Some(answered) = library::asked(parts, seen, said).await?
    {
        if answered.read.is_none() {
            return said_for_them(parts, seen, said, &answered.line, conversation, &now);
        }
        // The reading says its own first words, so the line goes on the screen only.
        screen.note(&answered.line);
        store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &answered.line, None)?;
        seen.messages.push(Message::user(contract::message(said, &[], None)));
        seen.messages.push(Message::assistant(json!({ "say": answered.line, "do": [] }).to_string()));
        return Ok(Chose { read: answered.read, ..Chose::default() });
    }
    let whole = earlier.map(|earlier| format!("{earlier} {said}"));
    let said = whole.as_deref().unwrap_or(said);
    // Told what they meant, the Mind reads their ask and the correction as one turn, without its reply to the misheard
    // words: given the correction alone, the small Mind kept to that reply. Memory keeps every turn as it was.
    let redone = correcting.then(|| corrections::redo(&seen.messages, said)).flatten();
    // What the engine caught and put right this turn, by kind only, for the trace.
    let mut caught: Vec<String> = Vec::new();
    if redone.is_some() {
        caught.push("misheard".into());
        seen.messages.truncate(seen.messages.len() - 2);
        screen.note("Corrected: answering what they asked again, with what they meant.");
    }

    // The engine's own checks go by the correction alone, so a lookup of the misheard words isn't run again.
    let words = Words {
        said,
        redone: redone.as_deref(),
        unsure,
        now: &now,
        conversation,
        opens,
        nudged,
        chatty,
        in_company: by.is_some() || !private,
    };
    let Under { recall, mut notes, follows, offered, looked_up, found, planned, smaller, carried } =
        under_their_words(parts, seen, words).await?;
    if let (Some(spoken), Some(found)) = (spoken, &found) {
        put_right(store, screen, turn, spoken, found)?;
    }
    let said = redone.as_deref().unwrap_or(said);
    let owner = store.setting(OWNER_NAME)?;
    let remembered = &recall.lines;
    let tagged = match &by {
        Some(who) => {
            notes.extend(who.notes(owner.as_deref()));
            who.said(said, owner.as_deref())
        }
        None => said.to_string(),
    };
    seen.in_company = by.is_some() || !private;
    seen.reads_ahead_as_company = people::reads_ahead_as_company(seen.in_company, by.is_some(), owner_known);
    let asked_last = asked_in_a_row(&seen.messages) > 0;
    let asked = Message::user(contract::message(&tagged, remembered, (!notes.is_empty()).then(|| notes.join("\n")).as_deref()));
    let kept = Message::user(contract::message(&tagged, remembered, None));
    let mut messages = vec![Message::system(mind.contract.system_prompt(
        &now,
        &store.preferences(contract::MOST_PREFERENCES)?,
        &profile(store, seen.in_company)?,
    ))];
    messages.extend(contract::history(&seen.messages));
    messages.push(asked);

    // Chatty mode asks back the way the reference speaker does, a question straight after a question included.
    let guarded = asked_last && !chatty;
    if let Some(mouth) = mouth {
        mouth.mark();
    }
    // That it's an AI is written before its first reply of the day, and again after three hours. Said aloud each day it
    // got in the way of the talk, and New York's law takes a written notice.
    if notice::due(store.setting(notice::SAID_AT)?.and_then(|said| said.parse().ok()), &now) {
        screen.note(notice::AI);
        store.set_setting(notice::SAID_AT, &at.to_string())?;
    }
    screen.ukoo();
    seen.flourishes.reply();
    let (mut asking, mut repeating) = (NoSecondQuestion::new(guarded), NoRepeat::new(said_in(&seen.messages)));
    // A note carried from an earlier turn, and their lines it never answered, aren't for reading out.
    let given: Vec<String> = carried.iter().cloned().chain(unanswered(&messages)).collect();
    let mut copying = NoCopy::new(&given);
    let Some((mut reply, mut played)) =
        speak(parts, &messages, said, None, start, (&mut asking, &mut repeating, &mut copying), &mut seen.flourishes).await?
    else {
        seen.unsaid = looked_up;
        return talked_over(parts, seen, conversation, kept, &[]);
    };
    screen.end_reply();
    // Everything it wrote was read out of what it was given: asked again without the note it read from.
    if copying.dropped && reply.say.trim().is_empty() && reply.actions.is_empty() {
        screen.note("It was only going to read out what it was given: asked again.");
        caught.push("copy".into());
        let rest: Vec<String> = notes.iter().filter(|note| Some(*note) != carried.as_ref()).cloned().collect();
        messages.pop();
        messages.push(Message::user(contract::message(&tagged, remembered, (!rest.is_empty()).then(|| rest.join("\n")).as_deref())));
        screen.ukoo();
        (asking, repeating, copying) = (NoSecondQuestion::new(guarded), NoRepeat::new(said_in(&seen.messages)), NoCopy::new(&given));
        let Some((again, again_played)) =
            speak(parts, &messages, said, None, start, (&mut asking, &mut repeating, &mut copying), &mut seen.flourishes).await?
        else {
            seen.unsaid = looked_up;
            return talked_over(parts, seen, conversation, kept, &[]);
        };
        screen.end_reply();
        if copying.dropped && again.say.trim().is_empty() {
            screen.note("It had only what it was given to read out: it said nothing.");
        }
        (reply, played) = (again, again_played);
    }
    // A laugh or a sigh that didn't play is taken out of what the Mind sees next, so it isn't copied.
    let unplayed = played.is_none() && flourish::words(&reply.say).trim() != reply.say.trim();
    as_spoken(&mut reply, &asking, &repeating, played, screen);
    // Everything it wrote it had said before, so nothing went out. Asked again, their words go to the Mind with a note
    // under them and without the reply, which the small Mind would copy.
    let took = reply.prefill.unwrap_or_default() + reply.writing.unwrap_or_default();
    let repeat = (repeating.dropped && reply.say.trim().is_empty()).then(|| on_repeat(took, repeating.times, said));
    if repeat == Some(OnRepeat::SayAgain) {
        screen.note("It was about to say that again, and another would keep you waiting as long: it said it again.");
        caught.push("said_again".into());
        say_left_out(parts, &mut reply, &repeating);
    } else if repeat == Some(OnRepeat::SayNothing) {
        screen.note("It was about to say that a third time, and the line asked for nothing: it said nothing.");
        caught.push("said_nothing".into());
    } else if repeat == Some(OnRepeat::AskAgain) {
        screen.note("It was about to say that again: asked for something new.");
        caught.push("repeat".into());
        let noted = [notes.as_slice(), &[contract::SAID_IT_ALREADY.to_string()]].concat().join("\n");
        messages.pop();
        messages.push(Message::user(contract::message(&tagged, remembered, Some(&noted))));
        screen.ukoo();
        let (mut asking, mut repeating) = (NoSecondQuestion::new(guarded), NoRepeat::new(said_in(&seen.messages)));
        let mut copying = NoCopy::new(&given);
        let Some((again, played)) =
            speak(parts, &messages, said, None, start, (&mut asking, &mut repeating, &mut copying), &mut seen.flourishes).await?
        else {
            seen.unsaid = looked_up;
            return talked_over(parts, seen, conversation, kept, &[]);
        };
        screen.end_reply();
        reply = again;
        as_spoken(&mut reply, &asking, &repeating, played, screen);
        // Said again even so: nothing to a line that asks nothing, otherwise the same answer, mostly the honest one.
        if reply.say.trim().is_empty() && repeating.dropped {
            if quiet_after(said) {
                screen.note("It had only what it had said before, and the line asked for nothing: it said nothing.");
            } else {
                screen.note("It had only what it had said before: it said that again.");
                say_left_out(parts, &mut reply, &repeating);
            }
        }
    }
    // A goodbye gets one back: UFren said "Thanks, that's all for now." back, and with their words left out, nothing
    // was said.
    if reply.say.trim().is_empty() && chatty::is_goodbye(said) {
        reply.say = SEE_YOU.to_string();
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        say_after(parts, &reply.say);
    }
    if !follows && promises_news(&reply.say) {
        caught.push("promised_news".into());
        screen.note("Fren said it would keep you posted, but nothing was set to follow: say \"keep me posted on …\", or `ukoo research follow <topic>`.");
    }

    // Fren's line before theirs: a yes to its offer asks for what it offered.
    let offer = last_said(&seen.messages);
    let unkept = keep_its_word(parts, &messages, &mut reply, start, looked_up.is_some(), (said, offer.as_deref())).await?;
    caught.extend(unkept.map(|claim| format!("unkept_{claim:?}").to_lowercase()));
    let mut changed = unkept.is_some();
    // Said already, so it corrects itself after: a lookup the correction chooses runs below like any other.
    if let Some(misstated) = guardian::misstates(&reply.say, &mind.contract.offered()) {
        let note = match misstated {
            Misstated::Denies(plainly) => {
                screen.note(&format!("Said it can't, but it can {plainly}: asked to correct itself."));
                caught.push("denied".into());
                contract::can_after_all(plainly)
            }
            Misstated::Promises => {
                screen.note("Promised what none of its skills does: asked to correct itself.");
                caught.push("promised_beyond".into());
                contract::cant_promise()
            }
        };
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        let wrong = reply.say.trim().to_string();
        let acts = !guardian::asks_about_itself(said);
        if !answer_again(parts, seen, &mut messages, &mut reply, (note, Some(contract::CORRECTS)), (guarded, start), |_| acts).await? {
            return talked_over(parts, seen, conversation, kept, &reply.actions);
        }
        // History and memory keep only the correction: a refusal left there made the small Mind refuse again (5/8 vs 8/8).
        if let Some(corrected) = reply.say.strip_prefix(&wrong).map(str::trim).filter(|corrected| !corrected.is_empty()) {
            reply.say = corrected.to_string();
            reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        }
        changed = true;
    }
    // After a lookup the answer is what was found: the camera's look, a rule, and another lookup, go.
    if looked_up.is_some() {
        let chose = reply.actions.len();
        reply.actions.retain(lookup::keeps);
        changed |= reply.actions.len() != chose;
    }
    // Looked up already, it says it'll look again: asked once more, with what was found and that it has looked.
    if let Some(note) = looked_up.as_deref().filter(|_| promises_a_lookup(&reply.say)) {
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        let again = contract::after_looking_up(&lookup::looked_already(note));
        let (before, top) = (reply.say.trim().to_string(), seen.reading.as_ref().and_then(Raised::found).and_then(lookup::top_find));
        if !answer_again(parts, seen, &mut messages, &mut reply, (again, None), (guarded, start), lookup::keeps).await? {
            seen.unsaid = Some(note.to_string());
            return talked_over(parts, seen, conversation, kept, &reply.actions);
        }
        top_find_if_unanswered(parts, &mut reply, &before, top);
    }

    // Chose to look something up: the engine looks, and the Mind answers again from what was found.
    let mut subject = reply.actions.iter().find_map(|skill| match skill {
        Skill::Lookup { query } => Some(query.clone()),
        _ => None,
    });
    // Asked outright to check something, a Mind that didn't look answers from nothing: the 1.7B looked in 1 of 6.
    let mut looked_for_it = false;
    if subject.is_none()
        && looked_up.is_none()
        && lookup::asks_to_look(said)
        && let Some(topic) = lookup::their_topic(said)
    {
        screen.note(&format!("It didn't look it up: looked up what they asked, \"{topic}\"."));
        reply.actions.push(Skill::Lookup { query: topic.clone() });
        subject = Some(topic);
        looked_for_it = true;
    }
    if let Some(topic) = subject.as_deref().and_then(|chose| lookup::their_topic_instead(chose, said)) {
        screen.note(&format!("Looked up what they asked, \"{topic}\", not \"{}\".", subject.unwrap_or_default()));
        for skill in &mut reply.actions {
            if let Skill::Lookup { query } = skill {
                query.clone_from(&topic);
            }
        }
        subject = Some(topic);
    }
    // With unasked lookups off, the Mind's own choice to look something up goes out only when they asked for one, and a
    // promise to look is taken back.
    let may = looking::unasked(store).unwrap_or(false) || lookup::asks_to_look(said);
    let mut took_back = false;
    if subject.is_some() && !may {
        screen.note("Not looked up: nobody asked, and looking things up without asking is off.");
        reply.actions.retain(|skill| !matches!(skill, Skill::Lookup { .. }));
        // A report asked for reads up when the talk pauses, so its promise to look is kept.
        let reads_later = ukoo_core::report::asked(said).is_some();
        if promises_a_lookup(&reply.say) && !reads_later {
            say_after(parts, looking::NOT_LOOKED_UP);
            reply.say = format!("{} {}", reply.say.trim(), looking::NOT_LOOKED_UP);
            took_back = true;
        }
        changed = true;
    }
    // The same lookup again in one talk finds the same pages, so the Mind answers from what it found before.
    let again = match subject.as_deref().filter(|_| may && !lookup::asks_to_look(said)) {
        Some(subject) => lookup::repeats(subject, &looking::looked_up_before(store, conversation)?),
        None => false,
    };
    if again {
        screen.note("Not looked up again: this talk looked it up already.");
        reply.actions.retain(|skill| !matches!(skill, Skill::Lookup { .. }));
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        let found = contract::after_looking_up(lookup::looked_already("").trim_end());
        let answered = !promises_a_lookup(&reply.say) && lookup::answers(&reply.say);
        if !answered && !answer_again(parts, seen, &mut messages, &mut reply, (found, None), (guarded, start), lookup::keeps).await? {
            return talked_over(parts, seen, conversation, kept, &reply.actions);
        }
    }
    let subject = subject.filter(|_| may && !again);
    if let Some(subject) = subject {
        let mut first = true;
        reply.actions.retain(|skill| match skill {
            Skill::Lookup { .. } => std::mem::take(&mut first),
            skill => lookup::keeps(skill),
        });
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
        let fetched = match lookup::chosen(&subject, said) {
            Some(asked) => look_up(store, lookups, screen, asked, conversation).await?,
            None => Looked::not(lookup::kept_home(&subject)),
        };
        // Its reply answered from nothing, so what was found is the answer, not an addition it may leave out.
        let found = if looked_for_it { Some(fetched.note.clone()) } else { answer_note(&reply.say, &fetched) };
        let note = fetched.note.clone();
        let top = fetched.riding.as_ref().and_then(Raised::found).and_then(lookup::top_find);
        if let Some(riding) = fetched.riding {
            if let (Some(spoken), Some(found)) = (spoken, riding.found()) {
                put_right(store, screen, turn, spoken, found)?;
            }
            seen.reading = Some(riding);
        }
        match found {
            Some(found) => {
                let found = contract::after_looking_up(&found);
                let before = reply.say.trim().to_string();
                if !answer_again(parts, seen, &mut messages, &mut reply, (found, None), (guarded, start), lookup::keeps).await? {
                    seen.unsaid = Some(note);
                    return talked_over(parts, seen, conversation, kept, &reply.actions);
                }
                top_find_if_unanswered(parts, &mut reply, &before, top);
            }
            None => screen.note("It had answered already, and the lookup found nothing to add."),
        }
    }

    // Asked to look, it takes a photo and answers again from what it saw.
    let mut looked = None;
    if let Some(eyes) = eyes.filter(|_| reply.actions.iter().any(|skill| matches!(skill, Skill::Look { .. }))) {
        screen.looking(true);
        // On a computer with little memory the Mind leaves while sight looks, and loads again to answer from what it saw.
        if Budget::here().mind_steps_aside_for_sight() {
            llama.unload(&mind.contract.model).await.ok();
        }
        let look = eyes.look(llama, said).await;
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
        let saw = contract::after_looking(look.as_ref().map(|look| look.note.as_str()));
        // One look a turn: another would see the same.
        let keeps = |skill: &Skill| !matches!(skill, Skill::Look { .. });
        if !answer_again(parts, seen, &mut messages, &mut reply, (saw, None), (guarded, start), keeps).await? {
            return talked_over(parts, seen, conversation, kept, &reply.actions);
        }
        looked = look;
    }

    // Following a remembered preference, it turned chatty mode on at a "hi" and opened the microphone to a video in the
    // room, so "on" counts only when the words are about chatting. Memory keeps what really happened.
    let unasked = reply.actions.iter().any(|skill| matches!(skill, Skill::Chatty { mode: Switch::On })) && !chatty::about_chatting(said);
    let sees = eyes.is_some();
    changed |= check_moves(parts, &mut reply, sees);
    // A map or a picture sends its name online: one they didn't ask to see goes, and is offered instead.
    let unasked_shows: Vec<String> =
        reply.actions.iter().filter(|skill| unasked_show(skill, said, offer.as_deref())).map(ToString::to_string).collect();
    if !unasked_shows.is_empty() {
        screen.note(&format!("Not looked up, since you didn't ask to see it: {}", unasked_shows.join(", ")));
        reply.actions.retain(|skill| !unasked_show(skill, said, offer.as_deref()));
        if !reply.say.trim_end().ends_with('?') {
            say_after(parts, WANT_TO_SEE);
            reply.say = format!("{} {WANT_TO_SEE}", reply.say.trim());
        }
        changed = true;
    }
    let mut tried = Vec::new();
    changed |= shows::carry_out(parts, &mut reply, said, offer.as_deref(), &mut tried).await;
    let raw = if unasked || asking.dropped || repeating.dropped || changed || unplayed {
        if unasked {
            reply.actions.retain(|skill| !matches!(skill, Skill::Chatty { .. }));
            screen.note("Chatty mode stays off until you ask for it.");
        }
        // What it read as history keeps a show not found, so it isn't taught to stop calling one; memory doesn't.
        let did: Vec<&Skill> = reply.actions.iter().chain(&tried).collect();
        // Memory keeps the promise and its taking back; history doesn't, or the small Mind says "Say \"look it up\" and I will"
        // turn after turn (holds_up_in_talk).
        let say = if took_back { looking::taken_back(&reply.say) } else { reply.say.clone() };
        json!({ "say": say, "do": did }).to_string()
    } else {
        reply.raw.clone()
    };
    let actions = (!reply.actions.is_empty()).then(|| serde_json::to_string(&reply.actions)).transpose()?;
    store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, &reply.say, actions.as_deref())?;
    if let Err(e) = library::answered(parts, seen, conversation, said, &reply.say) {
        screen.note(&format!("Couldn't keep the talk in the Library: {e:#}"));
    }
    // Laid out as asked, the plan is titled, kept and put on the page, where a chip on this line opens it again; in the
    // next pause the Mind lays it out as a document.
    if let Some(mut plan) = steps::laid_out(&reply.say).filter(|_| planned) {
        let history = contract::history(&seen.messages);
        plan.topic = docs::title(parts, &steps::title_talk(&history, said, &reply.say)).await;
        let steps = plan.steps.len();
        let id = docs::keep(store, screen, conversation, plan, Timestamp::now().as_second())?;
        let talk = layout::to_write(&history, said, &reply.say);
        seen.unlaid = Some(docs::Unlaid::new(id, steps, talk, layout::theirs(&history, said)));
        seen.plan = Some(id);
    }
    if let (Some((plan, step)), Some(parts)) = (smaller, steps::laid_out(&reply.say)) {
        docs::keep_parts(store, screen, plan, step, parts)?;
    }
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
        for change in pace {
            let now = mouth.change_pace(change);
            store.set_setting(VOICE_SPEED, &now.to_string())?;
            screen.note(&format!("Speaking {}.", paced(now)));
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
        "mind": mind.contract.model,
        "heard": if sound.is_some() { "voice" } else { "typed" },
        "recall_ms": recall.took.as_millis() as u64,
        "recalled": recall.ids().iter().map(ToString::to_string).collect::<Vec<_>>(),
        "prompt_tokens": reply.prompt_tokens,
        "prefill_ms": ms(reply.prefill),
        "first_word_ms": ms(reply.first_word),
        "first_sound_ms": ms(mouth.and_then(|m| m.first_sound(start))),
        "done_ms": reply.done.as_millis() as u64,
        "began_ms": began.as_millis() as u64,
        "hearing_ms": hearing.as_millis() as u64,
        "lines": joined,
        "skills": skills,
        "broke": reply.problem.is_some(),
        "caught": caught,
        "silent": reply.say.trim().is_empty(),
    }));
    // To the log, for support: how the turn went on this computer, never what was said.
    let caught = if caught.is_empty() { String::new() } else { format!(" · caught {}", caught.join(", ")) };
    eprintln!(
        "turn: {} · prompt {} tokens read in {} ms · first word {} ms · first sound {} ms · done {} ms · memory {}% free · hearing {} ms · began {} ms · lines {}{caught}",
        mind.contract.model,
        reply.prompt_tokens.unwrap_or(0),
        ms(reply.prefill).unwrap_or(0),
        ms(reply.first_word).unwrap_or(0),
        ms(mouth.and_then(|m| m.first_sound(start))).map_or("-".to_string(), |t| t.to_string()),
        reply.done.as_millis(),
        crate::mind::budget::free_percent().map_or("?".to_string(), |free| free.to_string()),
        hearing.as_millis(),
        began.as_millis(),
        joined,
    );
    // Kept before the read-ahead, so the next reply's prompt already has them.
    for (rule, lasts) in rules {
        let told = upkeep::NewRule { text: &rule, lasts, said, conversation, now: &now };
        match upkeep::keep_rule(store, llama, mind, embedder, told).await {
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
    Ok(Chose { sleep, chatty, asked: question, offered, read: None })
}

/// Streams a reply to the screen and the voice as it's written; none when someone talks over it. A laugh or a sigh it
/// opens with plays if `flourishes` allows; the one that played comes back with the reply.
async fn speak(
    parts: Parts<'_>,
    messages: &[Message],
    theirs: &str,
    lead: Option<&'static str>,
    start: Instant,
    (asking, repeating, copying): (&mut NoSecondQuestion, &mut NoRepeat, &mut NoCopy),
    flourishes: &mut Flourishes,
) -> Result<Option<(Reply, Option<Flourish>)>> {
    let Parts { llama, mind, mouth, screen, .. } = parts;
    let (mut spoken, mut directions, mut played) = (Spoken::default(), Directions::default(), None);
    // Asked for a plan or a step's smaller steps with the page open, the voice says them up to the second and the page shows
    // the rest.
    let lays_out = messages.last().is_some_and(|m| steps::lays_out(&m.content));
    let mut gist = (screen.watched() && lays_out).then(Gist::default);
    // A phone number goes out only if the Mind was given it, and while a plan is made, a time of day too. A time given
    // as now is the clock's.
    let planning = chatty::planning(&messages[..messages.len().saturating_sub(1)], theirs);
    let mut numbers = NoMadeUpNumber::new(Given::from(messages)).with_times(planning).with_now(&Zoned::now());
    // A step to do goes out without a time already gone.
    let mut gone = NoGoneTimes::new(lays_out, Zoned::now().date());
    let mut echo = NoEcho::new(theirs);
    // With a rover, "Pebble" is the rover's name; without one, the Mind calling itself that is its old training.
    let mut name = matches!(mind.contract.body, Body::Nothing).then(OwnName::default);
    let mut leads = LeadsWith::new(lead);
    let reply = mind.reply(llama, messages, start, |piece| {
        let words = directions.push(piece, &mut |flourish| {
            let plays = flourishes.allow(Instant::now());
            if plays {
                played = Some(flourish);
            }
            plays
        });
        let words = name.as_mut().map_or(words.clone(), |name| name.push(&words));
        deliver(
            &leads.push(&repeating.push(&gone.push(&numbers.push(&asking.push(&echo.push(&copying.push(&words))))))),
            screen,
            mouth,
            &mut spoken,
            gist.as_mut(),
        );
    });
    // Talked over mid-reply, the Mind stops writing: dropping the stream ends the request.
    let mut reply = match mouth {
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
    let last = directions.finish();
    let last = name.as_mut().map_or(last.clone(), |name| name.push(&last) + &name.finish().unwrap_or_default());
    let mut rest = repeating.push(&gone.push(&numbers.push(&asking.push(&echo.push(&copying.push(&last))))));
    rest.push_str(&repeating.push(&gone.push(&numbers.push(&asking.push(&echo.push(&copying.finish().unwrap_or_default()))))));
    rest.push_str(&repeating.push(&gone.push(&numbers.push(&asking.push(&echo.finish().unwrap_or_default())))));
    rest.push_str(&repeating.push(&gone.push(&numbers.push(&asking.finish().unwrap_or_default()))));
    rest.push_str(&repeating.push(&gone.push(&numbers.finish().unwrap_or_default())));
    rest.push_str(&repeating.push(&gone.finish().unwrap_or_default()));
    rest.push_str(&repeating.finish().unwrap_or_default());
    let mut rest = leads.push(&rest);
    rest.push_str(&leads.finish().unwrap_or_default());
    let not_given = numbers.changed && repeating.said.trim().is_empty();
    let instead = if numbers.was_a_time { numbers::WHAT_TIME } else { numbers::NOT_GIVEN };
    if not_given {
        rest.push_str(instead);
    }
    deliver(&rest, screen, mouth, &mut spoken, gist.as_mut());
    if name.is_some() {
        reply.say = own_name(&reply.say);
    }
    let left = match (gist.as_mut(), mouth) {
        (Some(gist), Some(mouth)) => {
            let (rest, left) = gist.finish();
            spoken.say(&rest, screen, mouth);
            left
        }
        _ => false,
    };
    if let Some(mouth) = mouth {
        spoken.finish(screen, mouth);
    }
    // The rest of the plan lights as Fren says it's on the screen.
    if let Some(mouth) = mouth.filter(|_| left) {
        mouth.say_shown(ON_SCREEN, screen.shown(spoken.page.all()), false);
    }
    if !gone.left_out.is_empty() {
        screen.note(&format!("Left out of the plan, already gone: {}.", gone.left_out.join(", ")));
    }
    if numbers.put_right {
        screen.note("It gave a time that isn't now as the time now: put right.");
    }
    // Memory and the history keep what was said, so a made-up number, a time gone or their words said back isn't seen and
    // copied.
    if numbers.changed || echo.dropped || copying.dropped || !gone.left_out.is_empty() {
        reply.say = if not_given { instead.to_string() } else { repeating.said.trim().to_string() };
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
    }
    if leads.added && !reply.say.trim().is_empty() {
        reply.say = leads.onto(&reply.say);
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
    }
    if echo.dropped && reply.say.is_empty() {
        let then = if chatty::is_goodbye(theirs) { "" } else { ", so it said nothing" };
        screen.note(&format!("It was only going to say your words back{then}."));
    } else if echo.dropped && std::env::var_os("UKOO_TRACE").is_some() {
        screen.note("trace: left off their words, said back at the start");
    }
    Ok(Some((reply, played)))
}

/// A reply on its way to the voice: cut into clauses, each lit on the page as it's said.
#[derive(Default)]
struct Spoken {
    clauses: Clauses,
    page: OnPage,
}

impl Spoken {
    /// Hands the voice the clauses `words` finishes.
    fn say(&mut self, words: &str, screen: &Screen, mouth: &Mouth) {
        for clause in self.clauses.clauses(words) {
            mouth.say_shown(&clause.words, screen.shown(self.page.at(clause.end)), false);
        }
    }

    /// Hands it the clause under way, finished or not.
    fn finish(&mut self, screen: &Screen, mouth: &Mouth) {
        if let Some(rest) = self.clauses.rest() {
            mouth.say_shown(&rest.words, screen.shown(self.page.at(rest.end)), false);
        }
    }
}

/// Words on their way to the screen and the voice, which says only a plan's `gist` when it has one. A laugh's or a sigh's
/// mark plays its sound there, after the words written before it, even mid-clause.
fn deliver(out: &str, screen: &Screen, mouth: Option<&Mouth>, spoken: &mut Spoken, mut gist: Option<&mut Gist>) {
    let mut rest = out;
    while !rest.is_empty() {
        let next = rest.char_indices().find_map(|(at, c)| Flourish::of_mark(c).map(|flourish| (at, c.len_utf8(), flourish)));
        let words = next.map_or(rest, |(at, _, _)| &rest[..at]);
        if !words.is_empty() {
            screen.piece(words);
            spoken.page.words(words);
            if let Some(mouth) = mouth {
                let words = gist.as_deref_mut().map_or_else(|| words.to_string(), |gist| gist.push(words));
                spoken.say(&words, screen, mouth);
            }
        }
        let Some((at, len, flourish)) = next else { break };
        screen.piece(flourish.shown());
        if let Some(mouth) = mouth {
            spoken.finish(screen, mouth);
        }
        let upto = spoken.page.unsaid(flourish.shown());
        if let Some(mouth) = mouth {
            mouth.flourish(flourish, Some(screen.shown(upto)));
        }
        rest = &rest[at + len..];
    }
}

/// What a look saw or a lookup found goes to the Mind under its first reply, and its answer is spoken after it: the reply
/// takes the answer's words, and the answer's skills that `keeps` lets through. False when they started talking.
async fn answer_again(
    parts: Parts<'_>,
    seen: &mut Seen,
    messages: &mut Vec<Message>,
    reply: &mut Reply,
    (found, lead): (String, Option<&'static str>),
    (guarded, start): (bool, Instant),
    keeps: impl Fn(&Skill) -> bool,
) -> Result<bool> {
    let screen = parts.screen;
    // Talked over while it looked: the voice stays stopped for the rest of the turn, so an answer now would go unsaid.
    if parts.mouth.is_some_and(Mouth::stopped) {
        return Ok(false);
    }
    messages.push(Message::assistant(reply.raw.clone()));
    messages.push(Message::user(found));
    screen.ukoo();
    let mut asking = NoSecondQuestion::new(guarded);
    let mut repeating = NoRepeat::new([said_in(&seen.messages), sentences(&reply.say)].concat());
    // The reply's first part already answered their words, so this part isn't checked for them.
    let Some((mut answer, mut played)) =
        speak(parts, messages, "", lead, start, (&mut asking, &mut repeating, &mut NoCopy::new(&[])), &mut seen.flourishes).await?
    else {
        return Ok(false);
    };
    screen.end_reply();
    // It only said its last line again, or promised to look once more: with nothing else of Fren's before it, the small
    // Minds copied "Let me look that up." instead of answering. Asked once more with what was found under their words,
    // and its last line out of sight.
    let only_again = (repeating.dropped && repeating.said.trim().is_empty()) || promises_a_lookup(&answer.say);
    if only_again && !answer.actions.iter().any(&keeps) {
        screen.note("It didn't answer from what was found: asked with it under their words.");
        if let Some((found, asked)) = under_their_words_again(messages) {
            messages.truncate(messages.len() - 3);
            messages.push(Message::user(format!("{asked}\n{found}")));
            screen.ukoo();
            (asking, repeating) =
                (NoSecondQuestion::new(guarded), NoRepeat::new([said_in(&seen.messages), sentences(&reply.say)].concat()));
            let Some((again, again_played)) =
                speak(parts, messages, "", lead, start, (&mut asking, &mut repeating, &mut NoCopy::new(&[])), &mut seen.flourishes).await?
            else {
                return Ok(false);
            };
            screen.end_reply();
            (answer, played) = (again, again_played);
        }
    }
    as_spoken(&mut answer, &asking, &repeating, played, screen);
    reply.say = format!("{} {}", reply.say.trim(), answer.say.trim()).trim().to_string();
    reply.actions.extend(answer.actions.into_iter().filter(|skill| keeps(skill)));
    reply.problem = reply.problem.take().or(answer.problem);
    reply.done = answer.done;
    reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
    Ok(true)
}

/// Still no answer after a lookup and the retry, only a promise or nothing: the small Minds kept promising to look on a
/// talk's first line. Fren says the top find itself, so asking to check something always brings something back.
fn top_find_if_unanswered(parts: Parts<'_>, reply: &mut Reply, before: &str, top: Option<String>) {
    let added = reply.say.trim().strip_prefix(before).unwrap_or(&reply.say).trim();
    if let Some(top) = top.filter(|_| added.is_empty() || promises_a_lookup(added)) {
        parts.screen.note("It didn't answer from what was found: Fren said the top find.");
        say_after(parts, &top);
        reply.say = format!("{} {top}", reply.say.trim());
        reply.raw = json!({ "say": reply.say, "do": reply.actions }).to_string();
    }
}

/// The note just added after Fren's last line, and the line of theirs before that line, when the messages end so.
fn under_their_words_again(messages: &[Message]) -> Option<(String, String)> {
    match messages {
        [.., asked, said, found] if asked.role == "user" && said.role == "assistant" && found.role == "user" => {
            Some((found.content.clone(), asked.content.clone()))
        }
        _ => None,
    }
}

/// Said it would, and didn't: asked once more, so what it said happens, or it says it won't. Saying it's stopping is
/// enough, since stopping is always safe. The claim it caught, which changed the reply.
async fn keep_its_word(
    parts: Parts<'_>,
    messages: &[Message],
    reply: &mut Reply,
    start: Instant,
    looked_up: bool,
    (said, offer): (&str, Option<&str>),
) -> Result<Option<Claim>> {
    let Parts { llama, mind, rover, eyes, screen, .. } = parts;
    let looks_up = reply.actions.iter().any(|skill| Claim::LookingUp.kept_by(skill));
    // After a lookup, "let me look" is about what was looked up, not the camera.
    let looks = eyes.is_some() && !looked_up && !looks_up;
    // Once the engine has looked it up, "let me look that up" asks for nothing more.
    let online = mind.contract.offered().contains(&"lookup") && !looked_up;
    let shows = mind.contract.offered().contains(&"show");
    let checked: Vec<Claim> = [
        (Claim::Moving, rover.is_some()),
        (Claim::Stopping, rover.is_some()),
        (Claim::Looking, looks),
        (Claim::LookingUp, online),
        (Claim::Showing, shows),
    ]
    .into_iter()
    .filter_map(|(claim, on)| on.then_some(claim))
    .collect();
    let Some(claim) = guardian::unkept(&reply.say, &reply.actions, &mind.contract.places(), &checked) else {
        return Ok(None);
    };
    match claim {
        Claim::Stopping => reply.actions.push(Skill::Stop {}),
        // Their words or Fren's name the map or picture: `shows::carry_out` shows it without asking the Mind again.
        Claim::Showing if promised_show(said, offer, &reply.say).is_some() => {}
        claim => {
            screen.note(&format!("Said it's {}, with nothing in \"do\": asking again.", claim.doing()));
            let mut again = messages.to_vec();
            again.push(Message::assistant(reply.raw.clone()));
            again.push(Message::user(contract::unkept(claim.doing())));
            // "Let me look" can mean the internet as well as the camera.
            let keeps = |skill: &Skill| claim.kept_by(skill) || (claim == Claim::Looking && online && Claim::LookingUp.kept_by(skill));
            let kept: Vec<Skill> = mind.reply(llama, &again, start, |_| {}).await?.actions.into_iter().filter(keeps).collect();
            if kept.is_empty() {
                say_after(parts, NOT_DOING);
                reply.say = format!("{} {NOT_DOING}", reply.say.trim());
            } else {
                reply.actions.extend(kept);
            }
        }
    }
    Ok(Some(claim))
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
        let refused: Vec<String> = guardian::refuse(&mut reply.actions, sees).iter().map(ToString::to_string).collect();
        screen.note(&format!("The Guardian refused: {}", refused.join(", ")));
        say_after(parts, &refusal);
        reply.say = format!("{} {refusal}", reply.say.trim());
        changed = true;
    }
    changed
}

/// A line the engine adds after the Mind's reply, spoken once the reply has been.
pub(super) fn say_after(parts: Parts<'_>, text: &str) {
    let Parts { mouth, screen, .. } = parts;
    screen.ukoo();
    screen.piece(text);
    screen.end_reply();
    if let Some(mouth) = mouth {
        mouth.say_shown(text, screen.shown(text.chars().count()), false);
    }
}

/// Says what was left out of a reply for having been said before.
fn say_left_out(parts: Parts<'_>, reply: &mut Reply, repeating: &NoRepeat) {
    reply.say = flourish::kept(&repeating.left_out, None);
    say_after(parts, &reply.say);
}

/// Memory keeps a reply as it was spoken: without a closing question or a sentence said before that were left off,
/// and with "(laughs)" or "(sighs)" only when one played.
fn as_spoken(reply: &mut Reply, asking: &NoSecondQuestion, repeating: &NoRepeat, played: Option<Flourish>, screen: &Screen) {
    reply.say = flourish::kept(&reply.say, played);
    if asking.dropped || repeating.dropped {
        if std::env::var_os("UKOO_TRACE").is_some() {
            let what = if repeating.dropped { "a sentence said before" } else { "a closing question, after one last time" };
            screen.note(&format!("trace: left off {what}, of \"{}\"", reply.say.trim()));
        }
        reply.say = repeating.said.trim().to_string();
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
        let said = looking::cut_short_in_history(&said, did);
        if !said.is_empty() || !did.is_empty() {
            seen.messages.push(Message::assistant(json!({ "say": said, "do": did }).to_string()));
        }
    }
    screen.note("Stopped: you started talking.");
    Ok(Chose::default())
}

/// Fren says `line` itself, without the Mind, and memory and the history keep it as its reply to `said`.
fn said_for_them(parts: Parts<'_>, seen: &mut Seen, said: &str, line: &str, conversation: i64, now: &Zoned) -> Result<Chose> {
    say_line(parts, line, false);
    parts.store.add_turn(conversation, Timestamp::now().as_second(), Speaker::Ukoo, line, None)?;
    seen.messages.push(Message::user(contract::message(said, &[], None)));
    seen.messages.push(Message::assistant(json!({ "say": line, "do": [] }).to_string()));
    read_ahead(parts, seen, now)?;
    Ok(Chose { asked: line.trim_end().ends_with('?'), ..Chose::default() })
}

/// Says a line Fren started itself, on the screen and aloud.
pub(super) fn say_line(parts: Parts<'_>, text: &str, loud: bool) {
    if let Some(mouth) = start_line(parts, text) {
        mouth.say_shown(text, parts.screen.shown(text.chars().count()), loud);
    }
}

/// Says a plan's line, after the alarm.
pub(super) fn say_reminder(parts: Parts<'_>, text: &str) {
    if let Some(mouth) = start_line(parts, text) {
        mouth.alarm();
        mouth.say_shown(text, parts.screen.shown(text.chars().count()), false);
    }
}

/// Shows a line of Fren's own and marks its start in the mouth. The mark drops whatever was queued before it, so a sound
/// that leads the line goes after this.
fn start_line<'a>(parts: Parts<'a>, text: &str) -> Option<&'a Mouth> {
    let Parts { mouth, screen, .. } = parts;
    screen.ukoo();
    screen.piece(text);
    screen.end_reply();
    if let Some(mouth) = mouth {
        mouth.mark();
    }
    mouth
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

/// Has the Mind read the next reply's prompt now, while they talk, so the reply reads only what's new. After every turn:
/// qwen3's template marks only the newest line "/no_think", so the next prompt stops matching the last one at that line.
pub(super) fn read_ahead(parts: Parts<'_>, seen: &Seen, now: &Zoned) -> Result<()> {
    let Parts { store, llama, mind, .. } = parts;
    let known = profile(store, seen.reads_ahead_as_company)?;
    let system = mind.contract.system_prompt(now, &store.preferences(contract::MOST_PREFERENCES)?, &known);
    let (model, messages, opts) = mind.read_ahead(system, &contract::history(&seen.messages));
    let llama = llama.clone();
    tokio::spawn(async move { llama.chat(&model, &messages, &opts, |_| {}).await.ok() });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_found_goes_under_the_line_it_answers() {
        let messages = [
            Message::system("prompt".into()),
            Message::user("check what's happening in big tech".into()),
            Message::assistant(r#"{"say":"Let me look that up.","do":[]}"#.into()),
            Message::user("(You just looked it up…)".into()),
        ];
        let (found, asked) = under_their_words_again(&messages).unwrap();
        assert_eq!((found.as_str(), asked.as_str()), ("(You just looked it up…)", "check what's happening in big tech"));
        assert!(under_their_words_again(&messages[..3]).is_none());
    }
}
