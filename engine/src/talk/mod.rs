//! The conversation: the chat loop, chatty mode, the beat after a quiet spell, the coach and the first meeting. How a reply's words
//! come out, laughs and sighs among them, is `ukoo-core`'s.

mod act;
pub mod beat;
pub mod chat;
pub mod chatty;
pub mod coach;
pub mod meeting;
pub mod onboarding;
pub mod quiet;
pub mod reply;
pub mod screen;
#[cfg(test)]
mod scripted;
pub mod trace;
mod turns;
