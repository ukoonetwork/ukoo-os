//! Fren's decisions that need no microphone, model, network or database: what the Mind reads, which skills it may
//! choose, how a reply's words come out, and which face shows. The engine and bench share them.

pub mod advice;
pub mod collate;
pub mod contract;
pub mod corrections;
pub mod count;
pub mod crisis;
pub mod face;
pub mod flourish;
pub mod guarded;
pub mod keeping;
pub mod layout;
pub mod library;
pub mod lookup;
pub mod manners;
pub mod music;
pub mod notice;
pub mod numbers;
pub mod phonemes;
pub mod referral;
pub mod report;
pub mod research;
pub mod skills;
pub mod smaller;
pub mod spelling;
pub mod starting;
pub mod steps;
pub mod text;
pub mod words;

use serde::Serialize;

/// One message of a conversation, as the Mind reads it.
#[derive(Clone, Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
    /// Pictures for a vision model, base64-encoded.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}

impl Message {
    pub fn system(content: String) -> Self {
        Self { role: "system", content, images: Vec::new() }
    }

    pub fn user(content: String) -> Self {
        Self { role: "user", content, images: Vec::new() }
    }

    pub fn assistant(content: String) -> Self {
        Self { role: "assistant", content, images: Vec::new() }
    }

    pub fn showing(content: String, image: String) -> Self {
        Self { role: "user", content, images: vec![image] }
    }
}
