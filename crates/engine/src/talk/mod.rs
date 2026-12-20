//! The conversation: the chat loop, chatty mode, the beat after a quiet spell, the coach, reading aloud, looking things
//! up, plans and reports, and the first meeting. How a reply's words come out, laughs and sighs among them, is `ukoo-core`'s.

mod act;
mod advice;
pub mod aloud;
pub mod beat;
pub mod chat;
pub mod chatty;
pub mod coach;
mod company;
#[cfg(test)]
mod corrected;
mod docs;
pub(crate) mod dropped;
#[cfg(test)]
mod echo_talk;
#[cfg(test)]
mod examples;
mod gather;
#[cfg(test)]
mod holds_up;
pub(crate) mod library;
mod lookup;
#[cfg(test)]
mod lookup_pages;
pub mod meeting;
mod memories;
mod notes;
pub mod onboarding;
mod people;
pub mod quiet;
pub mod reply;
mod report;
mod sarcasm;
pub mod screen;
#[cfg(test)]
mod scripted;
mod settings;
mod shows;
#[cfg(test)]
mod shows_again;
#[cfg(test)]
mod staged;
mod start;
pub use start::How;
mod still;
mod topics;
pub mod trace;
mod turns;
#[cfg(test)]
mod vm_talk;
