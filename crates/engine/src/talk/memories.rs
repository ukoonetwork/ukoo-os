//! The page's Memory view: everything Fren remembers, how its facts link up, one conversation's lines with what was
//! learned in it, what recall brings back for some words, and one memory forgotten for good with what goes with it
//! (MEMORY-PRIVACY.md, section 7).

use std::collections::BTreeMap;

use anyhow::Result;
use jiff::Zoned;
use ukoo_protocol::{FromClient, Line, Matched, Older, Remembered, Reminder, Spoke, Talk, ToClient};

use crate::memory::aloud;
use crate::memory::cli::forgot;
use crate::memory::docs::Kept;
use crate::memory::links;
use crate::memory::plans::Plan;
use crate::memory::recall::{self, Request, Scored};
use crate::memory::store::{Fact, MemoryId, PROFILE_AT, Speaker, Store};
use crate::memory::upkeep;
use crate::talk::chat::Parts;
use crate::talk::chatty::OWNER_NAME;
use crate::talk::docs::listed;

// The store's lists take a limit; this one leaves nothing out.
const EVERY: usize = i64::MAX as usize;
/// The most pieces a search brings back: a reply brings the Mind `recall::MOST`.
const SEARCHED: usize = 20;

/// Answers what the Memory view asked: the memory, its links, a conversation or a search; after a forget, the memory again.
pub(super) async fn from_page(parts: Parts<'_>, message: FromClient) -> Result<()> {
    let Parts { store, ollama, embedder, screen, .. } = parts;
    match message {
        FromClient::Memory => screen.to_page(shown(store)?),
        // Every fact against every other takes a moment once there are thousands, so it's done beside the talk.
        FromClient::MemoryLinks => {
            let facts = store.fact_vectors()?;
            if let Some(page) = screen.page.clone() {
                tokio::task::spawn_blocking(move || page.send(linked(facts)));
            }
        }
        FromClient::OpenConversation { conversation } => match opened(store, conversation)? {
            Some(opened) => screen.to_page(opened),
            None => screen.note(&format!("There's no c{conversation} to open: it was forgotten.")),
        },
        FromClient::Recall { text } => {
            let request = Request { most: SEARCHED, ..Request::new(&text) };
            let scored = match recall::recall(store, ollama, embedder, &request, &Zoned::now()).await {
                Ok(found) => found.scored,
                Err(e) => {
                    screen.note(&format!("Couldn't search the memory: {e:#}"));
                    Vec::new()
                }
            };
            screen.to_page(recalled(text, &scored, &store.docs()?, &store.doc_conversations()?));
        }
        FromClient::ForgetFact { .. } | FromClient::ForgetConversation { .. } | FromClient::ForgetReminder { .. } => {
            screen.note(&forgotten(store, &message)?);
            screen.to_page(shown(store)?);
        }
        _ => {}
    }
    Ok(())
}

/// Everything the Memory view lists: how Fren sees them and what it calls them, the facts and rules nothing has replaced,
/// the reminders, and the conversations with how much came from each.
pub(super) fn shown(store: &Store) -> Result<ToClient> {
    let (facts, plans) = (store.facts(EVERY)?, store.plans(EVERY)?);
    let mut from: BTreeMap<i64, [usize; 3]> = BTreeMap::new();
    for conversation in facts.iter().filter_map(|fact| fact.conversation) {
        from.entry(conversation).or_default()[0] += 1;
    }
    for plan in &plans {
        from.entry(plan.conversation).or_default()[1] += 1;
    }
    for conversation in store.doc_conversations()?.into_values() {
        from.entry(conversation).or_default()[2] += 1;
    }
    let conversations = store.conversations(EVERY)?.into_iter().map(|c| {
        let [facts, reminders, docs] = from.get(&c.id).copied().unwrap_or_default();
        let (going, turns) = (c.ended_at.is_none(), c.turns as usize);
        Talk { conversation: c.id, gist: c.gist, going, started_at: c.started_at, last_at: c.last_turn_at, turns, facts, reminders, docs }
    });
    let profile = upkeep::profile(store)?;
    let profile_at = store.setting(PROFILE_AT)?.and_then(|at| at.parse().ok()).filter(|_| !profile.is_empty());
    Ok(ToClient::Memory {
        profile,
        profile_at,
        called: store.setting(OWNER_NAME)?,
        facts: facts.iter().filter(|fact| fact.replaced_by.is_none()).map(|fact| remembered(fact, &facts)).collect(),
        reminders: plans.iter().map(reminder).collect(),
        conversations: conversations.collect(),
    })
}

/// How close each fact the Memory view lists is to the others, for its graph, from their vectors.
fn linked(facts: Vec<(i64, Vec<f32>)>) -> ToClient {
    ToClient::MemoryLinks { links: links::closest(facts) }
}

/// One conversation's lines, and everything learned in it, older versions of facts included: all of it goes with it.
fn opened(store: &Store, id: i64) -> Result<Option<ToClient>> {
    if store.conversation(id)?.is_none() {
        return Ok(None);
    }
    let facts = store.facts(EVERY)?;
    // A reply cut off before a word of it was said leaves an empty line that only keeps what Fren did.
    let lines = store
        .turns(id)?
        .into_iter()
        .filter(|turn| !turn.text.trim().is_empty())
        .map(|turn| Line { kind: if turn.speaker == Speaker::Person { Spoke::Said } else { Spoke::Reply }, text: turn.text });
    let made_in = store.doc_conversations()?;
    Ok(Some(ToClient::Conversation {
        conversation: id,
        lines: lines.collect(),
        facts: facts.iter().filter(|fact| fact.conversation == Some(id)).map(|fact| remembered(fact, &facts)).collect(),
        reminders: store.plans(EVERY)?.iter().filter(|plan| plan.conversation == id).map(reminder).collect(),
        docs: store.docs()?.iter().filter(|doc| made_in.get(&doc.id()) == Some(&id)).map(|doc| listed(doc, &made_in)).collect(),
    }))
}

/// A fact as the page shows it, with the older versions it replaced, newest first, found among `facts`.
fn remembered(fact: &Fact, facts: &[Fact]) -> Remembered {
    let (mut older, mut newer) = (Vec::<&Fact>::new(), vec![fact.id]);
    while let Some(id) = newer.pop() {
        // Each version once, so a chain that loops back can't go on for ever.
        let found: Vec<&Fact> =
            facts.iter().filter(|f| f.replaced_by == Some(id) && f.id != fact.id && older.iter().all(|o| o.id != f.id)).collect();
        newer.extend(found.iter().map(|version| version.id));
        older.extend(found);
    }
    older.sort_by_key(|version| std::cmp::Reverse((version.created_at, version.id)));
    Remembered {
        fact: fact.id,
        kind: fact.kind.clone(),
        text: fact.text.clone(),
        evidence: fact.evidence.clone(),
        at: fact.created_at,
        conversation: fact.conversation,
        ends_at: fact.ends_at,
        replaced: older.into_iter().map(|version| Older { text: version.text.clone(), at: version.created_at }).collect(),
        replaced_by: fact.replaced_by,
    }
}

fn reminder(plan: &Plan) -> Reminder {
    Reminder {
        reminder: plan.id,
        said: plan.said.clone(),
        due_at: plan.due_at,
        deadline: plan.deadline,
        asked: plan.asked,
        state: plan.state.to_string(),
        at: plan.created_at,
        conversation: plan.conversation,
    }
}

/// What recall picked for `text`, once a memory, in the order it came; and the kept documents whose titles have every word
/// of three letters or more, with the conversations they were made in from `made_in`.
fn recalled(text: String, scored: &[Scored], kept: &[Kept], made_in: &BTreeMap<i64, i64>) -> ToClient {
    let (mut facts, mut conversations) = (Vec::new(), Vec::<Matched>::new());
    for piece in scored.iter().filter(|piece| piece.picked) {
        match piece.id {
            MemoryId::Fact(id) if !facts.contains(&id) => facts.push(id),
            MemoryId::Conversation(id) if conversations.iter().all(|m| m.conversation != id) => {
                conversations.push(Matched { conversation: id, line: piece.shown.clone() })
            }
            _ => {}
        }
    }
    let words: Vec<String> =
        text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() >= 3).map(str::to_lowercase).collect();
    let titled = |doc: &&Kept| !words.is_empty() && words.iter().all(|word| doc.topic().to_lowercase().contains(word.as_str()));
    let docs = kept.iter().filter(titled).map(|doc| listed(doc, made_in)).collect();
    ToClient::Recalled { text, facts, conversations, docs }
}

/// Forgets what was asked for good, with what goes with it, and says what went. The conversation still going stays: its
/// lines are still being written.
fn forgotten(store: &Store, asked: &FromClient) -> Result<String> {
    Ok(match *asked {
        FromClient::ForgetFact { fact } => {
            let id = MemoryId::Fact(fact);
            match store.forget(id)? {
                Some(went) => forgot(id, 0, went),
                None => format!("There's no {id}: it was forgotten already."),
            }
        }
        FromClient::ForgetConversation { conversation } => {
            let id = MemoryId::Conversation(conversation);
            match store.conversation(conversation)? {
                None => format!("There's no {id}: it was forgotten already."),
                Some(going) if going.ended_at.is_none() => format!("{id} is still going: it can be forgotten once it ends."),
                Some(ended) => {
                    let reading = aloud::saved(store)?.is_some();
                    let said = forgot(id, ended.turns, store.forget(id)?.unwrap_or_default());
                    if reading {
                        format!("{said} The reading Fren had paused went too: any forgotten conversation takes it.")
                    } else {
                        said
                    }
                }
            }
        }
        FromClient::ForgetReminder { reminder } => {
            if store.forget_plan(reminder)? {
                format!("Forgot p{reminder}.")
            } else {
                format!("There's no p{reminder}: it was forgotten already.")
            }
        }
        _ => String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use ukoo_core::steps::LaidOut;
    use ukoo_protocol::{Link, Listed};

    use crate::memory::plans::NewPlan;
    use crate::memory::store::PROFILE;

    /// A memory as the design draws it: a fact that replaced one from an older talk, a rule for the day, a reminder and a
    /// plan from the same talk, and a talk still going. The ids: the two talks, the old fact, the new one, the rule.
    fn kept() -> (Store, [i64; 6]) {
        let store = Store::in_memory().unwrap();
        let coast = store.start_conversation(1_000).unwrap();
        store.add_turn(coast, 1_000, Speaker::Person, "Maybe a trip to the coast.", None).unwrap();
        store.end_conversation(coast).unwrap();
        store.set_summary(coast, "Amara thought of the coast.", "talked about a trip", &[]).unwrap();
        let old = store.add_fact("fact", "Amara is thinking of a trip to the coast.", "a trip to the coast", coast, 1_000, &[1.0]).unwrap();

        let lamu = store.start_conversation(2_000).unwrap();
        for (at, speaker, text, actions) in [
            (2_000, Speaker::Person, "Remind me to call the plumber at nine.", None),
            (2_010, Speaker::Ukoo, "Done: nine o'clock.", None),
            (2_020, Speaker::Person, "I want to go to Lamu in March, four days or so.", None),
            (2_030, Speaker::Ukoo, "", Some(r#"[{"skill":"plan"}]"#)),
        ] {
            store.add_turn(lamu, at, speaker, text, actions).unwrap();
        }
        store.end_conversation(lamu).unwrap();
        store.set_summary(lamu, "Amara wants four days on Lamu.", "talked about a trip to Lamu and the plumber", &[]).unwrap();
        let new = store.add_fact("fact", "Amara is planning four days on Lamu in March.", "four days or so", lamu, 2_020, &[1.0]).unwrap();
        store.replace_fact(old, new).unwrap();
        let rule = store.add_fact("preference", "Fren keeps answers short before ten.", "keep it short", lamu, 2_005, &[1.0]).unwrap();
        store.end_at(rule, 9_000).unwrap();
        let plan = NewPlan { conversation: lamu, said: "call the plumber", asked: true, due_at: 3_000, deadline: false, now: 2_000 };
        store.add_plan(&plan).unwrap();
        let trip = LaidOut { topic: "Trip to Lamu in March".into(), steps: vec!["Book the flight".into()], after: String::new() };
        store.keep_plan(lamu, &trip, 2_040).unwrap();

        let going = store.start_conversation(5_000).unwrap();
        store.add_turn(going, 5_000, Speaker::Person, "Hi.", None).unwrap();
        store.set_setting(PROFILE, r#"["Amara lives in Nairobi."]"#).unwrap();
        store.set_setting(PROFILE_AT, "4000").unwrap();
        store.set_setting(OWNER_NAME, "Amara").unwrap();
        (store, [coast, lamu, going, old, new, rule])
    }

    fn docs_listed(store: &Store) -> Vec<Listed> {
        let made_in = store.doc_conversations().unwrap();
        store.docs().unwrap().iter().map(|doc| listed(doc, &made_in)).collect()
    }

    #[test]
    fn the_memory_view_gets_every_fact_rule_reminder_and_conversation() {
        let (store, [coast, lamu, going, _, new, rule]) = kept();
        let ToClient::Memory { profile, profile_at, called, facts, reminders, conversations } = shown(&store).unwrap() else {
            unreachable!()
        };
        assert_eq!((profile, profile_at, called.as_deref()), (vec!["Amara lives in Nairobi.".to_string()], Some(4_000), Some("Amara")));
        let current: Vec<(i64, &str, Option<i64>, Vec<&str>)> = facts
            .iter()
            .map(|fact| (fact.fact, fact.kind.as_str(), fact.ends_at, fact.replaced.iter().map(|older| older.text.as_str()).collect()))
            .collect();
        assert_eq!(
            current,
            [(new, "fact", None, vec!["Amara is thinking of a trip to the coast."]), (rule, "preference", Some(9_000), vec![])],
            "newest first, each with what it replaced"
        );
        assert_eq!((facts[0].evidence.as_str(), facts[0].at, facts[0].conversation), ("four days or so", 2_020, Some(lamu)));
        assert_eq!(facts[0].replaced, [Older { text: "Amara is thinking of a trip to the coast.".into(), at: 1_000 }]);
        assert_eq!(reminders.len(), 1);
        assert_eq!(
            (reminders[0].said.as_str(), reminders[0].due_at, reminders[0].state.as_str(), reminders[0].asked),
            ("call the plumber", 3_000, "waiting", true)
        );
        let listed: Vec<_> = conversations
            .iter()
            .map(|c| (c.conversation, c.gist.as_deref(), c.going, c.last_at, c.turns, [c.facts, c.reminders, c.docs]))
            .collect();
        assert_eq!(
            listed,
            [
                (going, None, true, 5_000, 1, [0, 0, 0]),
                (lamu, Some("talked about a trip to Lamu and the plumber"), false, 2_030, 4, [2, 1, 1]),
                (coast, Some("talked about a trip"), false, 1_000, 1, [1, 0, 0]),
            ],
            "newest first; the older version counts with the talk it came from"
        );
    }

    #[test]
    fn a_memory_with_nothing_in_it_shows_nothing() {
        let store = Store::in_memory().unwrap();
        store.set_setting(PROFILE_AT, "4000").unwrap();
        let empty = ToClient::Memory {
            profile: Vec::new(),
            profile_at: None,
            called: None,
            facts: Vec::new(),
            reminders: Vec::new(),
            conversations: Vec::new(),
        };
        assert_eq!(shown(&store).unwrap(), empty, "a time with no profile says nothing");
        assert_eq!(linked(store.fact_vectors().unwrap()), ToClient::MemoryLinks { links: Vec::new() });
    }

    #[test]
    fn the_graph_links_the_facts_the_memory_view_lists() {
        let (store, [.., old, new, rule]) = kept();
        let ToClient::MemoryLinks { links } = linked(store.fact_vectors().unwrap()) else { unreachable!() };
        assert_eq!(links, [Link { a: new, b: rule, close: 1.0 }], "not f{old}, the older version f{new} replaced");
    }

    #[test]
    fn a_conversation_opens_with_its_lines_and_everything_learned_in_it() {
        let (store, [coast, lamu, _, old, new, rule]) = kept();
        let Some(ToClient::Conversation { conversation, lines, facts, reminders, docs }) = opened(&store, lamu).unwrap() else {
            unreachable!()
        };
        assert_eq!(conversation, lamu);
        let said: Vec<(Spoke, &str)> = lines.iter().map(|line| (line.kind, line.text.as_str())).collect();
        assert_eq!(
            said,
            [
                (Spoke::Said, "Remind me to call the plumber at nine."),
                (Spoke::Reply, "Done: nine o'clock."),
                (Spoke::Said, "I want to go to Lamu in March, four days or so."),
            ],
            "the empty line of a reply cut off before a word is left out"
        );
        assert_eq!(facts.iter().map(|fact| fact.fact).collect::<Vec<_>>(), [new, rule]);
        assert_eq!((reminders.len(), docs), (1, docs_listed(&store)));
        let Some(ToClient::Conversation { facts, reminders, docs, .. }) = opened(&store, coast).unwrap() else { unreachable!() };
        assert_eq!((facts.len(), facts[0].fact, facts[0].replaced_by), (1, old, Some(new)), "the older version, and what replaced it");
        assert!(reminders.is_empty() && docs.is_empty());
        assert_eq!(opened(&store, 99).unwrap(), None);
    }

    #[test]
    fn forgetting_takes_what_goes_with_it_and_leaves_the_conversation_still_going() {
        let (store, [_, lamu, going, old, new, rule]) = kept();
        let forget = |asked: FromClient| forgotten(&store, &asked).unwrap();
        assert_eq!(
            forget(FromClient::ForgetConversation { conversation: going }),
            format!("c{going} is still going: it can be forgotten once it ends.")
        );
        assert_eq!(store.turns(going).unwrap().len(), 1, "its lines are still being written");

        assert_eq!(forget(FromClient::ForgetFact { fact: new }), format!("Forgot f{new} and the older version it replaced."));
        assert!(store.fact(old).unwrap().is_none(), "the older version went with it");
        assert_eq!((store.setting(PROFILE).unwrap(), store.setting(PROFILE_AT).unwrap()), (None, None), "written again from what's left");
        assert_eq!(forget(FromClient::ForgetFact { fact: new }), format!("There's no f{new}: it was forgotten already."));

        let reminder = store.plans(EVERY).unwrap()[0].id;
        assert_eq!(
            forget(FromClient::ForgetConversation { conversation: lamu }),
            format!("Forgot c{lamu}, its 4 turns and the fact learned from it.")
        );
        assert!(store.fact(rule).unwrap().is_none(), "the rule learned in it");
        assert!(store.plans(EVERY).unwrap().is_empty() && store.docs().unwrap().is_empty(), "its reminder and its plan");
        assert_eq!(forget(FromClient::ForgetReminder { reminder }), format!("There's no p{reminder}: it was forgotten already."));
    }

    #[test]
    fn a_reminder_is_forgotten_on_its_own() {
        let (store, [_, lamu, ..]) = kept();
        let reminder = store.plans(EVERY).unwrap()[0].id;
        assert_eq!(forgotten(&store, &FromClient::ForgetReminder { reminder }).unwrap(), format!("Forgot p{reminder}."));
        assert!(store.plans(EVERY).unwrap().is_empty());
        assert_eq!(store.conversation(lamu).unwrap().unwrap().turns, 4, "the talk it came from stays");
        let ToClient::Memory { facts, .. } = shown(&store).unwrap() else { unreachable!() };
        assert_eq!(facts.len(), 2, "and what was learned in it");
    }

    #[test]
    fn a_search_shows_each_memory_recall_picked_once_and_the_documents_named_by_every_word() {
        let piece = |id, shown: &str, picked| Scored {
            id,
            from: 0,
            shown: shown.into(),
            similarity: 0.5,
            in_time: false,
            used: 0.0,
            score: 0.5,
            picked,
        };
        let scored = [
            piece(MemoryId::Fact(41), "Amara is planning four days on Lamu in March.", true),
            piece(MemoryId::Conversation(12), "Amara wants four days on Lamu in March.", true),
            piece(MemoryId::Conversation(12), "talked about a trip to Lamu and the plumber", true),
            piece(MemoryId::Fact(17), "Wanjiru has been to Lamu twice.", true),
            piece(MemoryId::Fact(9), "The plumber comes at nine.", false),
        ];
        let (store, _) = kept();
        let kept = store.docs().unwrap();
        let made_in = store.doc_conversations().unwrap();
        let ToClient::Recalled { text, facts, conversations, docs } = recalled("Lamu".into(), &scored, &kept, &made_in) else {
            unreachable!()
        };
        assert_eq!((text.as_str(), facts), ("Lamu", vec![41, 17]), "picked facts only, in recall's order");
        assert_eq!(
            conversations,
            [Matched { conversation: 12, line: "Amara wants four days on Lamu in March.".into() }],
            "once, with its best piece"
        );
        assert_eq!(docs, docs_listed(&store));
        for (words, found) in [("trip to lamu", 1), ("LAMU march", 1), ("lamu beach", 0), ("to", 0)] {
            let ToClient::Recalled { docs, .. } = recalled(words.into(), &[], &kept, &made_in) else { unreachable!() };
            assert_eq!(docs.len(), found, "{words}");
        }
    }
}
