//! Picking the Mind mid-run, with `/mind` or on the page: which installed models can talk, and what a name asks for.

use crate::mind::ollama::same;

/// A model that writes text can talk; one that only embeds can't.
pub fn can_talk(capabilities: &[String]) -> bool {
    capabilities.iter().any(|capability| capability == "completion")
}

/// What `/mind` says: the Mind in charge, and the others it can switch to.
pub fn listing(current: &str, minds: &[String]) -> String {
    let others: Vec<&str> = minds.iter().map(String::as_str).filter(|mind| !same(mind, current)).collect();
    if others.is_empty() {
        return format!("Thinking with {current}; no other installed model can talk.");
    }
    format!("Thinking with {current}. Others that can talk: {}. `/mind <name>` switches until Fren restarts.", others.join(", "))
}

/// The installed Mind `/mind <asked>` puts in charge instead of `current`, as Ollama names it, or why it can't.
pub fn choose(asked: &str, current: &str, minds: &[String]) -> Result<String, String> {
    match minds.iter().find(|mind| same(mind, asked)) {
        Some(mind) if same(mind, current) => Err(format!("Already thinking with {current}.")),
        Some(mind) => Ok(mind.clone()),
        None => Err(format!("{asked} isn't an installed model that can talk: /mind lists them.")),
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
    fn the_listing_names_the_others() {
        assert_eq!(
            listing("qwen3:14b", &minds()),
            "Thinking with qwen3:14b. Others that can talk: gemma3:4b, qwen3:8b. `/mind <name>` switches until Fren restarts."
        );
        assert_eq!(listing("qwen3:14b", &["qwen3:14b".into()]), "Thinking with qwen3:14b; no other installed model can talk.");
    }

    #[test]
    fn a_name_picks_an_installed_mind_other_than_the_one_in_charge() {
        assert_eq!(choose("qwen3:8b", "qwen3:14b", &minds()), Ok("qwen3:8b".into()));
        let latest = ["phi4:latest".into(), "qwen3:14b".into()];
        assert_eq!(choose("phi4", "qwen3:14b", &latest), Ok("phi4:latest".into()), "named as Ollama lists it");
        assert_eq!(choose("qwen3:14b", "qwen3:14b", &minds()), Err("Already thinking with qwen3:14b.".into()));
        assert_eq!(
            choose("qwen3:32b", "qwen3:14b", &minds()),
            Err("qwen3:32b isn't an installed model that can talk: /mind lists them.".into())
        );
    }
}
