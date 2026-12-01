//! The messages as the Mind reads them. Every eval was accepted on Ollama, whose template joined the system messages
//! at the top and joined neighbours of the same role; the model's own template, which llama.cpp's server uses, does
//! neither. Laid out this way first, both write the same prompt, to the character (LLAMA-CPP.md).

use crate::Message;

/// `messages` with every system message joined into the first, and each run of one role joined into one message,
/// their words and pictures in order.
pub fn collate(messages: &[Message]) -> Vec<Message> {
    let mut joined: Vec<Message> = Vec::new();
    for message in messages {
        match joined.last_mut() {
            Some(last) if last.role == message.role => {
                last.content.push_str("\n\n");
                last.content.push_str(&message.content);
                last.images.extend(message.images.iter().cloned());
            }
            _ => joined.push(message.clone()),
        }
    }
    let system: Vec<&str> = messages.iter().filter(|m| m.role == "system").map(|m| m.content.as_str()).collect();
    let rest = joined.into_iter().filter(|m| m.role != "system");
    if system.is_empty() { rest.collect() } else { std::iter::once(Message::system(system.join("\n\n"))).chain(rest).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid_out(messages: &[Message]) -> Vec<(&'static str, String)> {
        collate(messages).into_iter().map(|m| (m.role, m.content)).collect()
    }

    #[test]
    fn a_talk_reads_as_it_was_written() {
        let talk = [Message::system("S".into()), Message::user("a".into()), Message::assistant("b".into()), Message::user("c".into())];
        assert_eq!(laid_out(&talk), [("system", "S".into()), ("user", "a".into()), ("assistant", "b".into()), ("user", "c".into())]);
    }

    #[test]
    fn neighbours_of_one_role_join() {
        let lines = [Message::system("S".into()), Message::user("a".into()), Message::user("b".into())];
        assert_eq!(laid_out(&lines), [("system", "S".into()), ("user", "a\n\nb".into())]);
    }

    #[test]
    fn a_later_system_message_joins_the_first_and_parts_the_lines_around_it() {
        let lines = [Message::system("S".into()), Message::user("a".into()), Message::system("note".into()), Message::user("b".into())];
        assert_eq!(laid_out(&lines), [("system", "S\n\nnote".into()), ("user", "a".into()), ("user", "b".into())]);
    }

    #[test]
    fn an_opened_reply_stays_last() {
        let lines = [Message::user("a".into()), Message::assistant("{\"say\": \"".into())];
        assert_eq!(laid_out(&lines), [("user", "a".into()), ("assistant", "{\"say\": \"".into())]);
    }

    #[test]
    fn pictures_keep_their_order() {
        let lines = [Message::showing("a".into(), "one".into()), Message::showing("b".into(), "two".into())];
        let joined = collate(&lines);
        assert_eq!((joined.len(), joined[0].images.clone()), (1, vec!["one".to_string(), "two".to_string()]));
    }
}
