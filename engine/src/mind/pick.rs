//! Picking the Mind: the one Fren starts with, and mid-run, with `/mind` or on the page, which installed Minds it offers
//! and what a name asks for.

use ukoo_core::contract::MODEL;

use crate::mind::ollama::same;

/// The Mind Fren starts with unless told otherwise: the newest UFren student that passed every bar in
/// SMALL-MIND-LORA.md. The session that ships the next one moves this.
pub const DEFAULT: &str = "ufren:0.1-4b";

/// A model that writes text can talk; one that only embeds can't.
pub fn can_talk(capabilities: &[String]) -> bool {
    capabilities.iter().any(|capability| capability == "completion")
}

/// Whether `/mind` and the page offer an installed model: UFren, the 14b it learned from, and the Minds it was measured
/// against. Ollama's others stay out of the list.
pub fn offered(name: &str) -> bool {
    name.starts_with("ufren") || name.starts_with("gemma") || [MODEL, "qwen3:8b", "qwen3:4b"].iter().any(|kept| same(name, kept))
}

/// The Mind Fren starts with: the one `--mind` asks for, except that DEFAULT gives way to the 14b where Ollama doesn't
/// have it, saying why.
pub fn starting(asked: &str, installed: &[(String, String)]) -> (String, Option<String>) {
    if !same(asked, DEFAULT) || installed.iter().any(|(name, _)| same(name, DEFAULT)) {
        return (asked.to_string(), None);
    }
    (MODEL.to_string(), Some(format!("{DEFAULT} isn't installed, so Fren thinks with {MODEL}; `ukoo setup` gets it.")))
}

/// What `/mind` says: the Mind in charge, and the others it can switch to.
pub fn listing(current: &str, minds: &[String]) -> String {
    let others: Vec<&str> = minds.iter().map(String::as_str).filter(|mind| !same(mind, current)).collect();
    if others.is_empty() {
        return format!("Thinking with {current}; no other Mind is installed.");
    }
    format!("Thinking with {current}. Others: {}. `/mind <name>` switches until Fren restarts.", others.join(", "))
}

/// The installed Mind `/mind <asked>` puts in charge instead of `current`, as Ollama names it, or why it can't.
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
        ["gemma3:4b", "qwen3:14b", "qwen3:8b"].map(String::from).to_vec()
    }

    #[test]
    fn only_models_that_write_can_talk() {
        let has = |capabilities: &[&str]| capabilities.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(can_talk(&has(&["completion", "tools", "thinking"])));
        assert!(can_talk(&has(&["completion", "vision"])), "the eyes' model can talk too");
        assert!(!can_talk(&has(&["embedding"])));
        assert!(!can_talk(&[]));
    }

    #[test]
    fn ufren_and_the_minds_it_was_measured_against_are_offered() {
        for name in ["ufren-4b-v5:latest", "ufren:0.1-4b", "qwen3:14b", "qwen3:8b", "qwen3:4b", "gemma3:4b", "gemma4:e2b"] {
            assert!(offered(name), "{name}");
        }
        for name in ["pebble-4b-v4:latest", "qwen3:4b-instruct-2507-q4_K_M", "qwen3.5:4b", "phi4-mini:3.8b", "qwen3-vl:2b-instruct"] {
            assert!(!offered(name), "{name}");
        }
    }

    #[test]
    fn fren_starts_on_ufren_or_else_the_14b() {
        let installed = |names: &[&str]| names.iter().map(|name| (name.to_string(), String::new())).collect::<Vec<_>>();
        let both = installed(&["qwen3:14b", "ufren:0.1-4b"]);
        assert_eq!(starting(DEFAULT, &both), (DEFAULT.to_string(), None), "as Ollama lists it");
        assert_eq!(starting("qwen3:8b", &both), ("qwen3:8b".to_string(), None), "asked for by --mind");
        let (mind, why) = starting(DEFAULT, &installed(&["qwen3:14b"]));
        assert_eq!(mind, MODEL);
        assert_eq!(why.as_deref(), Some("ufren:0.1-4b isn't installed, so Fren thinks with qwen3:14b; `ukoo setup` gets it."));
        assert_eq!(starting("phi4", &[]).0, "phi4", "one asked for that isn't there fails as it loads, by its own name");
    }

    #[test]
    fn the_listing_names_the_others() {
        assert_eq!(
            listing("qwen3:14b", &minds()),
            "Thinking with qwen3:14b. Others: gemma3:4b, qwen3:8b. `/mind <name>` switches until Fren restarts."
        );
        assert_eq!(listing("qwen3:14b", &["qwen3:14b".into()]), "Thinking with qwen3:14b; no other Mind is installed.");
    }

    #[test]
    fn a_name_picks_an_installed_mind_other_than_the_one_in_charge() {
        assert_eq!(choose("qwen3:8b", "qwen3:14b", &minds()), Ok("qwen3:8b".into()));
        let latest = ["ufren-4b-v5:latest".into(), "qwen3:14b".into()];
        assert_eq!(choose("ufren-4b-v5", "qwen3:14b", &latest), Ok("ufren-4b-v5:latest".into()), "named as Ollama lists it");
        assert_eq!(choose("qwen3:14b", "qwen3:14b", &minds()), Err("Already thinking with qwen3:14b.".into()));
        assert_eq!(
            choose("qwen3:32b", "qwen3:14b", &minds()),
            Err("qwen3:32b isn't one of the Minds Fren offers: /mind lists them.".into())
        );
    }
}
