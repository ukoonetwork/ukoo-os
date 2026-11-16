//! The conversation: the chat loop, chatty mode, the beat after a quiet spell, the coach, reading aloud, looking things
//! up and the first meeting. How a reply's words come out, laughs and sighs among them, is `ukoo-core`'s.

mod act;
pub mod aloud;
pub mod beat;
pub mod chat;
pub mod chatty;
pub mod coach;
mod company;
#[cfg(test)]
mod corrected;
mod lookup;
pub mod meeting;
mod notes;
pub mod onboarding;
pub mod quiet;
pub mod reply;
pub mod screen;
#[cfg(test)]
mod scripted;
#[cfg(test)]
mod staged;
mod start;
pub mod trace;
mod turns;
