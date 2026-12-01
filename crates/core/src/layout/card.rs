//! A plan's layout as its card shows it: titles, facts and spans worded, each phase done, now or later, a goal's weeks
//! and checkpoints dated from the day it was made, and the lists with what's ticked off.

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::{ToSpan, Zoned};
use ukoo_protocol::{Checkpoint, ListKind, PhaseState, PlanFact, PlanItem, PlanLayout, PlanList, PlanPhase};

use super::{Form, Layout};

/// A plan's state beside its layout: the steps done, numbered from 1; each list's items ticked off, by the list's key
/// (`lists`); and when each phase was reached, by its number from 1.
#[derive(Debug)]
pub struct State<'a> {
    pub done: &'a [usize],
    pub ticked: &'a BTreeMap<String, Vec<usize>>,
    pub reached: &'a BTreeMap<usize, i64>,
}

/// Nothing done, ticked off or reached.
impl Default for State<'_> {
    fn default() -> Self {
        static NO_TICKS: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        static NONE_REACHED: BTreeMap<usize, i64> = BTreeMap::new();
        State { done: &[], ticked: &NO_TICKS, reached: &NONE_REACHED }
    }
}

/// Marks each phase reached at `at` once all its steps are done, and not reached once they aren't all.
pub fn reach(layout: &Layout, done: &[usize], reached: &mut BTreeMap<usize, i64>, at: i64) {
    for (i, phase) in layout.phases.iter().enumerate() {
        if phase.steps.iter().all(|step| done.contains(step)) {
            reached.entry(i + 1).or_insert(at);
        } else {
            reached.remove(&(i + 1));
        }
    }
}

/// The layout as the card shows it, worded on `now`'s clock for a plan made `made`.
pub fn shown(layout: &Layout, made: &Zoned, now: &Zoned, state: &State) -> PlanLayout {
    let start = layout.start.parse::<Date>().ok().filter(|_| layout.form == Form::Trip);
    let last_day = layout.phases.iter().map(|phase| phase.day).max().unwrap_or(0);
    let total_weeks: u32 = layout.phases.iter().map(|phase| phase.weeks).sum();
    let weekly = layout.form == Form::Goal && total_weeks > 0;
    let made_day = made.date();
    let week = weekly.then(|| {
        let days = made_day.until(now.date()).map_or(0, |span| span.get_days());
        u32::try_from(days / 7 + 1).unwrap_or(1).clamp(1, total_weeks)
    });
    let noon = |date: Date| date.at(12, 0, 0, 0).to_zoned(now.time_zone().clone()).map(|at| at.timestamp().as_second()).ok();
    let after_weeks = |weeks: u32| made_day.checked_add((7 * i64::from(weeks)).days()).ok();

    let first_open = layout.phases.iter().position(|phase| !phase.steps.iter().all(|step| state.done.contains(step)));
    let mut weeks_before = 0;
    let phases = layout
        .phases
        .iter()
        .enumerate()
        .map(|(i, phase)| {
            let (title, note) = if phase.day > 0 {
                let numbered = format!("Day {}", phase.day);
                let date = start.and_then(|start| start.checked_add(i64::from(phase.day - 1).days()).ok());
                let theme = Some(themed(&phase.name)).filter(|theme| !theme.is_empty());
                (date.map_or(numbered.clone(), |date| format!("{numbered} · {}", date.strftime("%a %-d %b"))), theme)
            } else if weekly {
                let (first, last) = (weeks_before + 1, weeks_before + phase.weeks);
                weeks_before = last;
                let numbered = if first == last { format!("Week {first}") } else { format!("Weeks {first}–{last}") };
                let theme = themed(&phase.name);
                (if theme.is_empty() { numbered } else { format!("{numbered} · {theme}") }, None)
            } else {
                (if phase.name.is_empty() { "Steps".to_string() } else { phase.name.clone() }, None)
            };
            let done = phase.steps.iter().all(|step| state.done.contains(step));
            let state_now = if done {
                PhaseState::Done
            } else if first_open == Some(i) {
                PhaseState::Now
            } else {
                PhaseState::Later
            };
            let checkpoint = (!phase.checkpoint.is_empty()).then(|| Checkpoint {
                text: phase.checkpoint.clone(),
                by: if weekly { after_weeks(weeks_before).and_then(noon) } else { None },
                reached: state.reached.get(&(i + 1)).copied().filter(|_| done),
            });
            PlanPhase {
                title,
                note,
                state: state_now,
                steps: phase.steps.clone(),
                weeks: weekly.then(|| [weeks_before + 1 - phase.weeks, weeks_before]),
                checkpoint,
            }
        })
        .collect();

    // Its last day as they said it, or the last it lays out.
    let trip_days = start.map(|start| {
        let laid_out = last_day.checked_sub(1).and_then(|more| start.checked_add(i64::from(more).days()).ok());
        (start, layout.end.parse::<Date>().ok().or(laid_out).unwrap_or(start))
    });
    let mut facts = Vec::new();
    let mut fact = |label: &str, value: &str| {
        if !value.is_empty() {
            facts.push(PlanFact { label: label.into(), value: value.into() });
        }
    };
    let span = match layout.form {
        Form::Trip => {
            fact("When", &trip_days.map(|(first, last)| between(first, last)).unwrap_or_default());
            fact("Where", &layout.place);
            fact("Budget you gave", &layout.budget);
            trip_days.map(|(first, last)| spanned(first, last))
        }
        Form::Goal => {
            fact("Finish line", &layout.finish);
            fact("Time it takes", &layout.effort);
            fact("This is", &week.map(|week| format!("Week {week} of {total_weeks}")).unwrap_or_default());
            let ends = after_weeks(total_weeks).filter(|_| weekly);
            ends.map(|ends| format!("{} · to {}", counted(total_weeks, "week"), ends.strftime("%-d %b")))
        }
        Form::Steps => {
            fact("Budget you gave", &layout.budget);
            None
        }
    };
    let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
    PlanLayout {
        form: layout.form.name().into(),
        goal: filled(&layout.goal),
        span,
        facts,
        phases,
        week,
        lists: lists(layout, state.ticked).into_iter().map(|(_, list)| list).collect(),
        check_in: filled(&layout.check_in),
    }
}

/// The key a ticked item of the card's list `list` (from 1) is kept under; none when that list doesn't tick off.
pub fn list_key(layout: &Layout, list: usize) -> Option<&'static str> {
    let lists = lists(layout, &BTreeMap::new());
    let (key, shown) = lists.get(list.checked_sub(1)?)?;
    matches!(shown.kind, ListKind::Check | ListKind::Book).then_some(*key)
}

/// How many items the list kept under `key` has.
pub fn list_len(layout: &Layout, key: &str) -> usize {
    match key {
        BRING => layout.bring.len(),
        BOOKINGS => layout.bookings.len(),
        _ => 0,
    }
}

const BRING: &str = "bring";
const BOOKINGS: &str = "bookings";
const WATCH: &str = "watch";

/// The lists beside the steps, in the order the card shows them, each with the key its ticks are kept under: a trip's
/// bookings, what to bring and what to watch out for; a goal's helps and watch-outs; what other plans need, and theirs.
fn lists(layout: &Layout, ticked: &BTreeMap<String, Vec<usize>>) -> Vec<(&'static str, PlanList)> {
    let done = |key: &str, n: usize| ticked.get(key).is_some_and(|ticked| ticked.contains(&n));
    let plain = |key: &'static str, items: &[String]| -> Vec<PlanItem> {
        items.iter().enumerate().map(|(i, text)| PlanItem { text: text.clone(), note: None, done: done(key, i + 1) }).collect()
    };
    let booked = layout
        .bookings
        .iter()
        .enumerate()
        .map(|(i, booking)| PlanItem {
            text: booking.what.clone(),
            note: (!booking.when.is_empty()).then(|| booking.when.clone()),
            done: done(BOOKINGS, i + 1),
        })
        .collect();
    let bring = match layout.form {
        Form::Trip => (ListKind::Check, "What to bring"),
        Form::Goal => (ListKind::Note, "What helps"),
        Form::Steps => (ListKind::Check, "What you'll need"),
    };
    [
        (BOOKINGS, ListKind::Book, "Bookings", booked),
        (BRING, bring.0, bring.1, plain(BRING, &layout.bring)),
        (WATCH, ListKind::Watch, "Watch out for", plain(WATCH, &layout.watch)),
    ]
    .into_iter()
    .filter(|(_, _, _, items)| !items.is_empty())
    .map(|(key, kind, title, items)| (key, PlanList { kind, title: title.into(), items }))
    .collect()
}

/// Two days as a phase or a trip's "When" says them: "Wed 10 Mar", "Wed 10 – Sun 14 Mar", "Sat 28 Feb – Tue 3 Mar".
fn between(first: Date, last: Date) -> String {
    if first == last {
        return first.strftime("%a %-d %b").to_string();
    }
    let from = if (first.year(), first.month()) == (last.year(), last.month()) { "%a %-d" } else { "%a %-d %b" };
    format!("{} – {}", first.strftime(from), last.strftime("%a %-d %b"))
}

/// A trip's days as its kicker says them: "10 to 14 March", "28 February to 3 March".
fn spanned(first: Date, last: Date) -> String {
    if first == last {
        return first.strftime("%-d %B").to_string();
    }
    let from = if (first.year(), first.month()) == (last.year(), last.month()) { "%-d" } else { "%-d %B" };
    format!("{} to {}", first.strftime(from), last.strftime("%-d %B"))
}

fn counted(n: u32, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

/// A phase's name without a time the engine words itself: "Week 1" names nothing more, and "Weeks 1–2: build the
/// habit" is "Build the habit".
fn themed(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let timed = words.len() >= 2
        && matches!(words[0].to_lowercase().trim_end_matches('s'), "week" | "day" | "month")
        && words[1].starts_with(|c: char| c.is_ascii_digit());
    if !timed {
        return name.to_string();
    }
    let rest = words[2..].join(" ");
    super::capital(rest.trim_start_matches(|c: char| matches!(c, ':' | '-' | '–' | '·' | ',') || c.is_whitespace()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Booking, Detail, Phase};

    // A trip as `checked` keeps it: before going, then a day each.
    fn lamu() -> Layout {
        let none = || Booking { what: String::new(), when: String::new() };
        Layout {
            form: Form::Trip,
            goal: "Four easy days: the beach at Shela, the old town on foot, and a dhow at sunset.".into(),
            start: "2027-03-10".into(),
            end: "2027-03-14".into(),
            place: "Lamu, Kenya".into(),
            budget: "KSh 80,000".into(),
            phases: vec![
                Phase { name: "Before you go".into(), steps: vec![1, 2], ..Phase::default() },
                Phase { name: "Arrive".into(), steps: vec![3], day: 1, ..Phase::default() },
                Phase { name: "The old town".into(), steps: vec![4, 5], day: 2, ..Phase::default() },
            ],
            details: BTreeMap::from([(3, Detail { time: "09:40".into(), place: "Manda jetty".into(), note: "10 min".into() })]),
            bring: ["Passport or ID", "Cash for the boats", "Sandals", "Hat and sunscreen"].map(String::from).to_vec(),
            bookings: vec![Booking { what: "Flight to Manda".into(), ..none() }, Booking { what: "Room in Shela".into(), ..none() }],
            watch: vec![
                "Sunset dhows fill up in March: book the day before.".into(),
                "The midday sun is strong: walk early or late.".into(),
            ],
            ..Layout::default()
        }
    }

    fn zoned(at: &str) -> Zoned {
        format!("{at}[UTC]").parse().unwrap()
    }

    #[test]
    fn a_trip_is_worded_with_its_days() {
        let layout = lamu();
        let (ticked, reached) = (BTreeMap::from([("bookings".to_string(), vec![1]), ("bring".to_string(), vec![2])]), BTreeMap::new());
        let shown = shown(
            &layout,
            &zoned("2026-11-24T14:20"),
            &zoned("2026-11-30T09:00"),
            &State { done: &[1], ticked: &ticked, reached: &reached },
        );
        assert_eq!((shown.form.as_str(), shown.span.as_deref()), ("trip", Some("10 to 14 March")));
        assert_eq!(
            shown.facts,
            [
                PlanFact { label: "When".into(), value: "Wed 10 – Sun 14 Mar".into() },
                PlanFact { label: "Where".into(), value: "Lamu, Kenya".into() },
                PlanFact { label: "Budget you gave".into(), value: "KSh 80,000".into() },
            ]
        );
        let titles: Vec<(&str, Option<&str>, PhaseState)> =
            shown.phases.iter().map(|phase| (phase.title.as_str(), phase.note.as_deref(), phase.state)).collect();
        assert_eq!(
            titles,
            [
                ("Before you go", None, PhaseState::Now),
                ("Day 1 · Wed 10 Mar", Some("Arrive"), PhaseState::Later),
                ("Day 2 · Thu 11 Mar", Some("The old town"), PhaseState::Later),
            ]
        );
        let lists: Vec<(ListKind, &str, Vec<bool>)> =
            shown.lists.iter().map(|list| (list.kind, list.title.as_str(), list.items.iter().map(|item| item.done).collect())).collect();
        assert_eq!(
            lists,
            [
                (ListKind::Book, "Bookings", vec![true, false]),
                (ListKind::Check, "What to bring", vec![false, true, false, false]),
                (ListKind::Watch, "Watch out for", vec![false, false]),
            ]
        );
        assert_eq!(
            (list_key(&layout, 1), list_key(&layout, 2), list_key(&layout, 3), list_key(&layout, 4)),
            (Some("bookings"), Some("bring"), None, None)
        );
        assert_eq!((shown.week, shown.check_in), (None, None));
    }

    #[test]
    fn a_goal_counts_its_weeks_from_the_day_it_was_made() {
        let layout = Layout {
            form: Form::Goal,
            goal: "From 2 km now to 10 km without stopping.".into(),
            finish: "10 km, no walking".into(),
            effort: "About 3 h a week".into(),
            phases: vec![
                Phase {
                    name: "Build the habit".into(),
                    steps: vec![1, 2],
                    weeks: 2,
                    checkpoint: "3 km without stopping".into(),
                    ..Phase::default()
                },
                Phase {
                    name: "Go longer".into(),
                    steps: vec![3, 4],
                    weeks: 3,
                    checkpoint: "6 km without stopping".into(),
                    ..Phase::default()
                },
                Phase { name: "Reach 10 km".into(), steps: vec![5], weeks: 3, ..Phase::default() },
            ],
            bring: vec!["Running shoes that fit".into()],
            check_in: "Sundays at 6 pm".into(),
            ..Layout::default()
        };
        let mut reached = BTreeMap::new();
        reach(&layout, &[1, 2, 3], &mut reached, 1_764_331_200);
        assert_eq!(reached, BTreeMap::from([(1, 1_764_331_200)]));
        let ticked = BTreeMap::new();
        let shown = shown(
            &layout,
            &zoned("2026-11-15T10:00"),
            &zoned("2026-11-30T09:00"),
            &State { done: &[1, 2, 3], ticked: &ticked, reached: &reached },
        );
        assert_eq!((shown.span.as_deref(), shown.week), (Some("8 weeks · to 10 Jan"), Some(3)));
        assert_eq!(shown.facts.last(), Some(&PlanFact { label: "This is".into(), value: "Week 3 of 8".into() }));
        let phases: Vec<(&str, PhaseState, Option<[u32; 2]>)> =
            shown.phases.iter().map(|phase| (phase.title.as_str(), phase.state, phase.weeks)).collect();
        assert_eq!(
            phases,
            [
                ("Weeks 1–2 · Build the habit", PhaseState::Done, Some([1, 2])),
                ("Weeks 3–5 · Go longer", PhaseState::Now, Some([3, 5])),
                ("Weeks 6–8 · Reach 10 km", PhaseState::Later, Some([6, 8])),
            ]
        );
        let first = shown.phases[0].checkpoint.as_ref().unwrap();
        assert_eq!((first.by, first.reached), (Some(zoned("2026-11-29T12:00").timestamp().as_second()), Some(1_764_331_200)));
        assert_eq!(shown.phases[1].checkpoint.as_ref().unwrap().by, Some(zoned("2026-12-20T12:00").timestamp().as_second()));
        assert_eq!(shown.phases[2].checkpoint, None);
        assert_eq!((shown.lists[0].kind, shown.lists[0].title.as_str()), (ListKind::Note, "What helps"));
        assert_eq!(list_key(&layout, 1), None, "what helps doesn't tick off");
        let late = super::shown(&layout, &zoned("2026-11-15T10:00"), &zoned("2027-06-01T09:00"), &State::default());
        assert_eq!(late.week, Some(8), "past its end it stays on its last week");
    }
}
