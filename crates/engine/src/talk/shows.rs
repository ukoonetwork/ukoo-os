//! What a reply puts on the face page: a map, a picture, a drawing of a thing, or a sketch of the talk's words.

use std::sync::atomic::Ordering;
use std::time::Duration;

use ukoo_core::skills::{
    ShowKind, Skill, THE_CAMP, asks_a_question, asks_for_a_drawing, asks_for_a_sketch, nowhere, promised_show, sketch_of_a_thing,
    tidy_sketch,
};
use ukoo_protocol::{Card, Shows, ToClient};

use crate::body::show::why_failed;
use crate::mind::Reply;
use crate::talk::chat::Parts;
use crate::talk::reply::say_after;

// What Fren says when asked to draw what a sketch can't: the board draws only words.
const CANT_DRAW: &str = "Actually, I can't draw pictures, only sketch what we've talked about.";
// Said after a map, picture or drawing the Mind said it would show and didn't ask for.
const HERE_IT_IS: &str = "Here it is.";

/// Carries out the reply's map, picture or sketch; a sketch of a thing ("sketch the nucleus") shows the drawing its
/// Wikipedia page leads with, and one asked for that the Mind left out is shown all the same. Whether the reply changed;
/// memory keeps only what was shown. A map, picture or drawing looked for and not found goes in `tried`, for the history
/// the Mind reads: with only "I couldn't find a map" there, it stopped calling show at all (shows_again_after_a_miss).
pub(super) async fn carry_out(parts: Parts<'_>, reply: &mut Reply, said: &str, offer: Option<&str>, tried: &mut Vec<Skill>) -> bool {
    let (asked, drawing) = (asks_for_a_sketch(said, offer), asks_for_a_drawing(said));
    let thing = sketch_of_a_thing(said).filter(|_| asked || drawing);
    if let Some(called) = reply.actions.iter().find(|skill| matches!(skill, Skill::Show { .. })).cloned() {
        let Skill::Show { kind, query } = &called else { unreachable!("found as a show") };
        // Asked for a diagram, a picture is its page's drawing: the photo a picture prefers isn't one.
        if let (ShowKind::Image, Some(query), Some(_)) = (kind, query, &thing)
            && diagram(parts, query).await
        {
            return false;
        }
        return match show(parts, *kind, query.as_deref()).await {
            Ok(what) => {
                parts.screen.note(&format!("Showing {what}."));
                false
            }
            Err(Missed { why, looked }) => {
                if looked {
                    tried.push(called);
                }
                say_after(parts, &why);
                reply.say = format!("{} {why}", reply.say.trim());
                reply.actions.retain(|skill| !matches!(skill, Skill::Show { .. }));
                true
            }
        };
    }
    if let Some(at) = reply.actions.iter().position(|skill| matches!(skill, Skill::Sketch { .. })) {
        if let (Some(thing), Skill::Sketch { topic, .. }) = (&thing, &reply.actions[at]) {
            let topic = topic.clone();
            for query in [topic.as_str(), thing.as_str()] {
                if diagram(parts, query).await {
                    reply.actions[at] = Skill::Show { kind: ShowKind::Image, query: Some(query.to_string()) };
                    return true;
                }
            }
        }
        return sketch(parts, reply, at, asked, drawing);
    }
    // A look shows the camera's photo, which is what "a picture of me" asks for.
    if reply.actions.iter().any(|skill| matches!(skill, Skill::Look { .. })) {
        return false;
    }
    if let Some(thing) = thing.clone() {
        let said_now = if diagram(parts, &thing).await {
            reply.actions.push(Skill::Show { kind: ShowKind::Image, query: Some(thing) });
            HERE_IT_IS.to_string()
        } else {
            let said_now = format!("I couldn't find a drawing of {thing}.");
            tried.push(Skill::Show { kind: ShowKind::Image, query: Some(thing) });
            said_now
        };
        say_after(parts, &said_now);
        reply.say = format!("{} {said_now}", reply.say.trim());
        return true;
    }
    let Some((kind, query)) = promised_show(said, offer, &reply.say) else {
        return false;
    };
    if kind == ShowKind::Image && thing.is_some() && diagram(parts, &query).await {
        reply.actions.push(Skill::Show { kind, query: Some(query) });
        say_after(parts, HERE_IT_IS);
        reply.say = format!("{} {HERE_IT_IS}", reply.say.trim());
        return true;
    }
    let said_now = match show(parts, kind, Some(&query)).await {
        Ok(what) => {
            parts.screen.note(&format!("Showing {what}, which the reply left out."));
            reply.actions.push(Skill::Show { kind, query: Some(query) });
            HERE_IT_IS.to_string()
        }
        Err(Missed { why, looked }) => {
            if looked {
                tried.push(Skill::Show { kind, query: Some(query) });
            }
            why
        }
    };
    say_after(parts, &said_now);
    reply.say = format!("{} {said_now}", reply.say.trim());
    true
}

/// Puts the drawing Wikipedia's page for `query` leads with on the face page; a diagram of a molecule is what its page
/// shows first. Whether it found one.
async fn diagram(parts: Parts<'_>, query: &str) -> bool {
    let screen = parts.screen;
    match parts.lookups.diagram(query).await {
        Ok(card) => {
            if !screen.watched() {
                screen.note(&format!("Nothing has the face page open to show it on: {}", screen.face()));
            }
            screen.show(card);
            screen.note(&format!("Showing a drawing of {query}."));
            true
        }
        Err(e) => {
            // To the log, for support: why, never what was asked for.
            eprintln!("drawing not found: {}", why_failed(&e));
            screen.note(&format!("No drawing of {query} found ({e:#})."));
            false
        }
    }
}

/// Puts the sketch at `at` on the face page as its tidied words, which replace the Mind's so memory keeps what was drawn;
/// with too few ideas left, says so instead, and unasked, leaves it out, saying why when asked to draw a thing. Whether
/// the reply changed.
fn sketch(parts: Parts<'_>, reply: &mut Reply, at: usize, asked: bool, drawing: bool) -> bool {
    if !asked {
        reply.actions.remove(at);
        if drawing {
            say_after(parts, CANT_DRAW);
            reply.say = format!("{} {CANT_DRAW}", reply.say.trim());
        } else {
            parts.screen.note("Sketches wait until you ask for one.");
        }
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
        screen.note(&format!("Nothing has the face page open to show it on: {}", screen.face()));
    }
    let caption = format!("{} ideas from this talk", tidied_ideas.len());
    let shows = Shows::Sketch { topic: tidied_topic.clone(), ideas: tidied_ideas.clone() };
    screen.show(Card { shows, title: "Sketch".into(), caption, source: None, link: None });
    screen.note(&format!("Sketching {tidied_topic}."));
    reply.actions[at] = Skill::Sketch { topic: tidied_topic, ideas: tidied_ideas };
    changed
}

/// Why a show didn't happen, in Fren's words, and whether it was looked for and not found, rather than not looked for.
struct Missed {
    why: String,
    looked: bool,
}

impl From<&str> for Missed {
    fn from(why: &str) -> Self {
        Missed { why: why.to_string(), looked: false }
    }
}

/// Puts what a show asks for on the face page, and says what; why not, when it can't.
async fn show(parts: Parts<'_>, kind: ShowKind, query: Option<&str>) -> Result<String, Missed> {
    let Parts { rover, eyes, lookups, screen, .. } = parts;
    let query = query.map(str::trim).filter(|query| !query.is_empty());
    let camp = |query: &str| query.to_lowercase().contains("camp") || THE_CAMP.contains(&query.to_lowercase().as_str());
    let looked_up = |found: anyhow::Result<Card>, failed: String| {
        found.map_err(|e| {
            let what = match kind {
                ShowKind::Map => "map",
                ShowKind::Image => "picture",
                ShowKind::Camera => "camera photo",
            };
            // To the log, for support: why, never what was asked for.
            eprintln!("{what} not found: {}", why_failed(&e));
            screen.note(&format!("{failed} ({e:#})"));
            // The camera is Fren's own; a map or picture not found is one worth trying again.
            Missed { why: failed, looked: kind != ShowKind::Camera }
        })
    };
    if query.is_some_and(asks_a_question) && kind != ShowKind::Camera {
        return Err("I can only show pictures and maps.".into());
    }
    if kind == ShowKind::Map && rover.is_none() && query.is_some_and(nowhere) {
        return Err("I don't know where we are, so I can't put us on a map.".into());
    }
    let (card, what) = match (kind, query, rover) {
        (ShowKind::Camera, _, _) => match eyes {
            Some(eyes) => {
                screen.looking(true);
                let photo = eyes.snapshot().await;
                screen.looking(false);
                (looked_up(photo, "My camera didn't work.".into())?, "the camera's photo".to_string())
            }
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
        screen.note(&format!("Nothing has the face page open to show it on: {}", screen.face()));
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
