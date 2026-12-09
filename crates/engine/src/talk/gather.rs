//! Lines heard while Fren was still answering, taken as one turn. Answered one by one, a Mind slower than the talk falls
//! further behind with every line, each reply to something said a minute before.

use std::collections::VecDeque;

use tokio::sync::mpsc::UnboundedReceiver;

use crate::audio::ears::Heard;

/// What was heard next: anything held back from the last gathering first.
pub(super) async fn next(hearing: &mut Option<UnboundedReceiver<Heard>>, held: &mut VecDeque<Heard>) -> Option<Heard> {
    match held.pop_front() {
        Some(heard) => Some(heard),
        None => super::chat::next(hearing).await,
    }
}

/// `first`, with the lines already waiting behind it as one, and how many lines that is. Only lines next to each other
/// join: anything else waiting, "stop" or its name, stops the gathering and is held to be taken next, in order.
pub(super) fn gather(first: Heard, hearing: &mut Option<UnboundedReceiver<Heard>>, held: &mut VecDeque<Heard>) -> (Heard, usize) {
    let (Heard::Words { .. }, true) = (&first, held.is_empty()) else {
        return (first, 1);
    };
    let Some(channel) = hearing else {
        return (first, 1);
    };
    let (mut gathered, mut lines, mut after) = (first, 1, Vec::new());
    while let Ok(heard) = channel.try_recv() {
        match heard {
            Heard::Words { .. } => {
                gathered = join(gathered, heard);
                lines += 1;
                // Showed the line just joined, as it was said.
                after.clear();
            }
            Heard::Hearing(_) => after.push(heard),
            other => {
                after.push(other);
                break;
            }
        }
    }
    held.extend(after);
    (gathered, lines)
}

/// Two lines as one, timed as the later: a reply is timed from when they last finished.
fn join(earlier: Heard, later: Heard) -> Heard {
    match (earlier, later) {
        (
            Heard::Words { text, lasted, over, mut sound, mut unsure, .. },
            Heard::Words { text: more, ended, took, lasted: more_lasted, over: more_over, sound: more_sound, unsure: more_unsure },
        ) => {
            sound.extend(more_sound);
            for word in more_unsure {
                if !unsure.contains(&word) {
                    unsure.push(word);
                }
            }
            Heard::Words {
                text: format!("{} {}", text.trim_end(), more.trim_start()),
                ended,
                took,
                lasted: lasted.saturating_add(more_lasted),
                over: over || more_over,
                sound,
                unsure,
            }
        }
        (earlier, _) => earlier,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;

    use super::*;

    fn words(text: &str, unsure: &[&str]) -> Heard {
        Heard::Words {
            text: text.into(),
            ended: Instant::now(),
            took: Duration::from_millis(300),
            lasted: Duration::from_secs(1),
            over: false,
            sound: vec![0.0; 16],
            unsure: unsure.iter().map(ToString::to_string).collect(),
        }
    }

    fn text(heard: &Heard) -> &str {
        match heard {
            Heard::Words { text, .. } => text,
            _ => panic!("not words"),
        }
    }

    #[test]
    fn three_lines_waiting_while_it_answered_are_one_turn() {
        let (send, receive) = mpsc::unbounded_channel();
        let mut hearing = Some(receive);
        let mut held = VecDeque::new();
        send.send(Heard::Hearing("and what".into())).unwrap();
        send.send(words("and what about tomorrow?", &["tomorrow"])).unwrap();
        send.send(words("Also, is it windy?", &["tomorrow", "windy"])).unwrap();
        let (heard, lines) = gather(words("Is it raining?", &[]), &mut hearing, &mut held);
        assert_eq!(lines, 3);
        assert_eq!(text(&heard), "Is it raining? and what about tomorrow? Also, is it windy?");
        let Heard::Words { lasted, sound, unsure, .. } = heard else { unreachable!() };
        assert_eq!((lasted, sound.len()), (Duration::from_secs(3), 48));
        assert_eq!(unsure, ["tomorrow", "windy"]);
        assert!(held.is_empty(), "the line shown as it was said went with it");
    }

    #[test]
    fn a_stop_waiting_ends_the_gathering_and_is_taken_next_in_order() {
        let (send, receive) = mpsc::unbounded_channel();
        let mut hearing = Some(receive);
        let mut held = VecDeque::new();
        send.send(words("tell me a story", &[])).unwrap();
        send.send(Heard::Hearing("st".into())).unwrap();
        send.send(Heard::Stopped { halted: false }).unwrap();
        send.send(words("a short one", &[])).unwrap();
        let (heard, lines) = gather(words("Hey.", &[]), &mut hearing, &mut held);
        assert_eq!((text(&heard), lines), ("Hey. tell me a story", 2));
        assert!(matches!(held.front(), Some(Heard::Hearing(_))));
        assert!(matches!(held.get(1), Some(Heard::Stopped { .. })));
        assert_eq!(held.len(), 2);
        // What came after the stop is still waiting, and nothing joins while anything is held.
        let (next, lines) = gather(Heard::Called, &mut hearing, &mut held);
        assert!(matches!(next, Heard::Called) && lines == 1);
        assert_eq!(text(&hearing.as_mut().unwrap().try_recv().unwrap()), "a short one");
    }

    #[tokio::test]
    async fn what_was_held_is_heard_before_anything_newer() {
        let (send, receive) = mpsc::unbounded_channel();
        let mut hearing = Some(receive);
        let mut held = VecDeque::from([Heard::Called]);
        send.send(words("newer", &[])).unwrap();
        assert!(matches!(next(&mut hearing, &mut held).await, Some(Heard::Called)));
        assert_eq!(text(&next(&mut hearing, &mut held).await.unwrap()), "newer");
    }
}
