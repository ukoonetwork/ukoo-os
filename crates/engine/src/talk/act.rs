//! What a reply's skills do once memory has kept it. A look and a show are done before that, in `reply::take_turn`, since
//! one is answered and the other may change what's said; the match here still names them, so a new skill can't be left
//! without a place.

use ukoo_core::skills::{Lasts, Skill, Speed, Switch, moves};

/// A reply's skills, sorted by what each does.
#[derive(Debug, Default)]
pub(super) struct Effects {
    pub(super) sleep: bool,
    /// The first chatty switch, if any.
    pub(super) chatty: Option<Switch>,
    pub(super) pace: Vec<Speed>,
    /// The rules to keep, trimmed; an empty one is nothing to keep.
    pub(super) rules: Vec<(String, Lasts)>,
    /// What the body does, in order.
    pub(super) moves: Vec<Skill>,
}

/// Sorts `actions`; `sees` is a look through the computer's camera rather than the body's.
pub(super) fn effects(actions: Vec<Skill>, sees: bool) -> Effects {
    let mut effects = Effects::default();
    for skill in actions {
        match &skill {
            Skill::Sleep {} => effects.sleep = true,
            Skill::Chatty { mode } => effects.chatty = effects.chatty.or(Some(*mode)),
            Skill::Pace { speed } => effects.pace.push(*speed),
            Skill::Rule { rule, lasts } if !rule.trim().is_empty() => effects.rules.push((rule.trim().to_string(), *lasts)),
            Skill::Rule { .. } => {}
            // Done already: answered from what was seen or found, or put on the face page.
            Skill::Look { .. } | Skill::Show { .. } | Skill::Sketch { .. } | Skill::Lookup { .. } => {}
            Skill::DriveTo { .. } | Skill::Drive { .. } | Skill::Turn { .. } | Skill::Stop {} | Skill::Scan {} => {}
        }
        if moves(&skill, sees) {
            effects.moves.push(skill);
        }
    }
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use ukoo_core::skills::LookDirection;

    #[test]
    fn each_skill_goes_where_it_acts() {
        let reply = || {
            vec![
                Skill::Sleep {},
                Skill::Chatty { mode: Switch::On },
                Skill::Chatty { mode: Switch::Off },
                Skill::Pace { speed: Speed::Slower },
                Skill::Rule { rule: "  ".into(), lasts: Lasts::Today },
                Skill::Rule { rule: " Call me Sam. ".into(), lasts: Lasts::Always },
                Skill::DriveTo { target: "red_tent".into() },
                Skill::Look { direction: Some(LookDirection::Left) },
            ]
        };
        let sorted = effects(reply(), true);
        assert!(sorted.sleep);
        assert_eq!(sorted.chatty, Some(Switch::On), "the first switch");
        assert_eq!(sorted.pace, [Speed::Slower]);
        assert_eq!(sorted.rules, [("Call me Sam.".to_string(), Lasts::Always)]);
        let named = |moves: &[Skill]| moves.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(named(&sorted.moves), ["drive_to red_tent"], "a look through the computer's camera isn't the body's");
        assert_eq!(named(&effects(reply(), false).moves), ["drive_to red_tent", "look left"]);
        let none = effects(Vec::new(), false);
        assert!(!none.sleep && none.chatty.is_none() && none.pace.is_empty() && none.rules.is_empty() && none.moves.is_empty());
    }
}
