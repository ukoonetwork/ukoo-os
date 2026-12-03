//! Picking the Mind: the one Fren starts with, and mid-run, with `/mind` or on the page, which Minds it offers and what
//! a name asks for.

use crate::mind::llama::same;

/// The Mind Fren starts with unless told otherwise: the newest UFren the owner made the default, on ollama.com for setup
/// to fetch. UFren 0.3 since 3 Dec, though it keeps 59 of 66 rules against 0.2's 65 (UFREN-0.3.md).
pub const DEFAULT: &str = "ufren:0.3-4b";

/// What `/mind` says: the Mind in charge, and the others it can switch to.
pub fn listing(current: &str, minds: &[String]) -> String {
    let others: Vec<&str> = minds.iter().map(String::as_str).filter(|mind| !same(mind, current)).collect();
    if others.is_empty() {
        return format!("Thinking with {current}; no other Mind is installed.");
    }
    format!("Thinking with {current}. Others: {}. `/mind <name>` switches until Fren restarts.", others.join(", "))
}

/// The Mind `/mind <asked>` puts in charge instead of `current`, by the name this computer has it under, or why it
/// can't.
pub fn choose(asked: &str, current: &str, minds: &[String]) -> Result<String, String> {
    match minds.iter().find(|mind| same(mind, asked)) {
        Some(mind) if same(mind, current) => Err(format!("Already thinking with {current}.")),
        Some(mind) => Ok(mind.clone()),
        None => Err(format!("{asked} isn't one of the Minds Fren offers: /mind lists them.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minds() -> Vec<String> {
        ["gemma3-4b", "qwen3-14b", "ufren:0.1-4b"].map(String::from).to_vec()
    }

    #[test]
    fn the_listing_names_the_others() {
        assert_eq!(
            listing("ufren:0.1-4b", &minds()),
            "Thinking with ufren:0.1-4b. Others: gemma3-4b, qwen3-14b. `/mind <name>` switches until Fren restarts."
        );
        assert_eq!(listing("ufren:0.1-4b", &["ufren:0.1-4b".into()]), "Thinking with ufren:0.1-4b; no other Mind is installed.");
    }

    #[test]
    fn a_name_picks_a_mind_on_this_computer_other_than_the_one_in_charge() {
        assert_eq!(choose("qwen3-14b", "ufren:0.1-4b", &minds()), Ok("qwen3-14b".into()));
        assert_eq!(choose("qwen3:14b", "ufren:0.1-4b", &minds()), Ok("qwen3-14b".into()), "as Ollama named it, and its file");
        assert_eq!(choose("ufren-0.1-4b", "ufren:0.1-4b", &minds()), Err("Already thinking with ufren:0.1-4b.".into()));
        assert_eq!(
            choose("qwen3:32b", "ufren:0.1-4b", &minds()),
            Err("qwen3:32b isn't one of the Minds Fren offers: /mind lists them.".into())
        );
    }
}
