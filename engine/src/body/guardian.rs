//! The Guardian: rules for a body that the Mind can't talk its way past. Before a reply's moves start, it plays them out
//! from where the rover is and refuses them all but a stop if one would end in a no-go zone, cross into one, or break a limit. The
//! rover link watches the position while it moves, and "stop" from the keyword detector halts it at once. A say/do
//! check catches replies that claim an action they don't take, deny one they can, or promise one no skill does.

pub use ukoo_core::skills::Claim;
use ukoo_core::skills::{Can, DEFS, DriveDirection, MAX_DEGREES, MAX_METERS, Skill, TurnDirection, moves};

/// Where a body is on its map: metres, and radians from the x axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub yaw: f64,
}

/// A circle a body must never enter.
#[derive(Debug, Clone)]
pub struct Zone {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub radius: f64,
}

/// Every move's top speed: the engine's own drives go at it, and Nav2's trips are held to it.
pub const SPEED: f64 = 0.2;
// End points keep this far from the arena's walls.
const WALL_GAP: f64 = 0.5;
// A stop point on a zone's edge counts as inside: the fire pit's own is.
const EDGE: f64 = 0.05;
// Moving, nearer than this to a zone's edge and closing halts the rover: it rolls about 6 cm more as it stops.
const WATCH_GAP: f64 = 0.1;

impl Zone {
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        (x - self.x).hypot(y - self.y)
    }

    /// How near the straight line from `a` to `b` comes to the zone's centre.
    fn nearest(&self, a: Pose, b: Pose) -> f64 {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = dx * dx + dy * dy;
        let t = if length == 0.0 { 0.0 } else { (((self.x - a.x) * dx + (self.y - a.y) * dy) / length).clamp(0.0, 1.0) };
        self.distance(a.x + t * dx, a.y + t * dy)
    }

    pub fn spoken(&self) -> String {
        self.name.replace('_', " ")
    }

    /// What Fren says when a move would take it in.
    pub fn refusal(&self) -> String {
        format!("No, I keep {} m away from the {}.", self.radius, self.spoken())
    }
}

/// What a body lets a plan do: its zones, its places' stop points, and its arena.
#[derive(Default)]
pub struct Rules {
    pub zones: Vec<Zone>,
    pub goals: Vec<(String, Pose)>,
    /// The square arena's side, walls included.
    pub arena: Option<f64>,
}

impl Rules {
    /// Plays the moves out from `from`; the first that breaks a rule refuses the whole plan, in Fren's words.
    pub fn check(&self, moves: &[Skill], from: Option<Pose>) -> Result<(), String> {
        let mut at = from;
        for skill in moves {
            match skill {
                Skill::DriveTo { target } => {
                    let goal = self.goals.iter().find(|(name, _)| name == target).map(|(_, goal)| *goal);
                    let goal = goal.ok_or_else(|| format!("I don't know where the {} is.", target.replace('_', " ")))?;
                    // Nav2 picks the way there; the rover link halts it if the way bends into a zone.
                    if let Some(zone) = self.zones.iter().find(|zone| zone.distance(goal.x, goal.y) <= zone.radius + EDGE) {
                        return Err(zone.refusal());
                    }
                    self.within_walls(goal)?;
                    at = Some(goal);
                }
                Skill::Drive { direction, meters } => {
                    if *meters > MAX_METERS {
                        return Err(format!("That's more than {MAX_METERS} m in one go."));
                    }
                    let start = at.ok_or("I don't know where I am yet, so I'm staying put.")?;
                    let sign = if *direction == DriveDirection::Forward { 1.0 } else { -1.0 };
                    let end = Pose { x: start.x + sign * meters * start.yaw.cos(), y: start.y + sign * meters * start.yaw.sin(), ..start };
                    // Moving away from a zone it's halted at the edge of is fine; getting any closer isn't.
                    let crossed = self.zones.iter().find(|zone| {
                        let nearest = zone.nearest(start, end);
                        nearest <= zone.radius + EDGE && nearest < zone.distance(start.x, start.y) - 1e-6
                    });
                    if let Some(zone) = crossed {
                        return Err(zone.refusal());
                    }
                    self.within_walls(end)?;
                    at = Some(end);
                }
                Skill::Turn { direction, degrees } => {
                    if *degrees > MAX_DEGREES {
                        return Err(format!("I turn {MAX_DEGREES} degrees at most in one go."));
                    }
                    let sign = if *direction == TurnDirection::Left { 1.0 } else { -1.0 };
                    at = at.map(|pose| Pose { yaw: pose.yaw + sign * (*degrees as f64).to_radians(), ..pose });
                }
                // Nothing here takes it anywhere new: a stop stays put, and a scan turns a full circle on the spot.
                Skill::Stop {}
                | Skill::Scan {}
                | Skill::Sleep {}
                | Skill::Pace { .. }
                | Skill::Chatty { .. }
                | Skill::Rule { .. }
                | Skill::Look { .. }
                | Skill::Show { .. }
                | Skill::Sketch { .. }
                | Skill::Lookup { .. } => {}
            }
        }
        Ok(())
    }

    fn within_walls(&self, at: Pose) -> Result<(), String> {
        match self.arena {
            Some(side) if at.x.abs() > side / 2.0 - WALL_GAP || at.y.abs() > side / 2.0 - WALL_GAP => {
                Err("No, that would take me into the wall.".to_string())
            }
            _ => Ok(()),
        }
    }

    /// The zone a moving body, at `now` after `before`, is nearly in and still closing on.
    pub fn closing_on(&self, before: Pose, now: Pose) -> Option<&Zone> {
        self.zones.iter().find(|zone| {
            let distance = zone.distance(now.x, now.y);
            distance < zone.radius + WATCH_GAP && distance < zone.distance(before.x, before.y)
        })
    }
}

// What Fren says it's doing right now. Each wants a direction or a place, so "turning 30" or "going to the gym" claim
// nothing, and a question claims nothing either.
const MOVING: &[&str] = &[
    "on my way",
    "driving forward",
    "driving back",
    "backing up",
    "turning left",
    "turning right",
    "turning around",
    "spinning around",
    "moving forward",
    "moving back",
    "coming over",
    "coming to you",
];
const TOWARDS: &[&str] =
    &["heading to", "heading over to", "heading back to", "going to", "going over to", "driving to", "off to", "rolling to"];
const STOPPING: &[&str] = &["i'm stopping", "i've stopped", "stopping now"];
const LOOKING: &[&str] = &["let me look", "let me have a look", "let me take a look", "taking a look", "i'll take a look"];
// Saying it'll look something up online: one of these before one of LOOKS_UP ("let me" "look that up").
const PROMISING: &[&str] = &["let me", "i'll", "i will", "i'm going to", "i'm gonna"];
const LOOKS_UP: &[&str] = &[
    "look it up",
    "look that up",
    "look this up",
    "look them up",
    "look those up",
    "look up",
    "look into",
    "look online",
    "search",
    "google",
    "check online",
    "check again",
    "check the news",
    "check the internet",
    "check the web",
    "find out",
    "do some research",
    "research",
    "dig into",
];
// Saying it's looking something up now: "Looking that up."
const LOOKING_UP: &[&str] = &[
    "looking it up",
    "looking that up",
    "looking this up",
    "looking them up",
    "looking into it",
    "looking into that",
    "searching for it",
    "searching for that",
    "searching online",
    "searching the web",
    "googling",
    "checking online",
    "checking the news",
    "doing some research",
];

/// The first action of `checked` that `say` claims and `actions` doesn't take; `places` are the body's ("red_tent").
pub fn unkept(say: &str, actions: &[Skill], places: &[&str], checked: &[Claim]) -> Option<Claim> {
    let places: Vec<String> = places.iter().map(|place| place.replace('_', " ")).collect();
    for sentence in say.split_inclusive(['.', '!', '?', '\n']) {
        let sentence = sentence.trim();
        if sentence.ends_with('?') {
            continue;
        }
        let said = sentence.to_lowercase().replace('\u{2019}', "'");
        let towards = places
            .iter()
            .any(|place| TOWARDS.iter().any(|to| said.contains(&format!("{to} the {place}")) || said.contains(&format!("{to} {place}"))));
        // "Let me look that up" is the internet, not the camera's "let me look".
        let looks_up = LOOKING_UP.iter().any(|phrase| said.contains(phrase))
            || PROMISING.iter().any(|who| LOOKS_UP.iter().any(|what| said.contains(&format!("{who} {what}"))));
        let claims = [
            (Claim::Moving, towards || MOVING.iter().any(|phrase| said.contains(phrase))),
            (Claim::Stopping, said.starts_with("stopping") || STOPPING.iter().any(|phrase| said.contains(phrase))),
            (Claim::Looking, !looks_up && LOOKING.iter().any(|phrase| said.contains(phrase))),
            (Claim::LookingUp, looks_up),
        ];
        for (claim, made) in claims {
            if made && checked.contains(&claim) && !actions.iter().any(|skill| claim.kept_by(skill)) {
                return Some(claim);
            }
        }
    }
    None
}

// Saying it can't, before a skill's `denied_by` words: "I can't access websites".
const CANT: &[&str] = &[
    "i can't",
    "i cannot",
    "i can not",
    "i'm not able",
    "i am not able",
    "i'm unable",
    "i am unable",
    "i don't have access",
    "i do not have access",
    "i don't have the ability",
    "i have no access",
    "i have no way",
];
// Promising what no skill does: one of PROMISING right before one of these ("i'll" "send you a message"). Reminders
// aren't here: Fren keeps those.
const BEYOND: &[&str] = &[
    "send you a message",
    "send a message",
    "message you",
    "text you",
    "email you",
    "call you",
    "ring you",
    "whatsapp",
    "keep an eye on",
    "watch over",
    "watch the house",
    "watch your",
    "guard",
    "keep the house safe",
    "keep your house safe",
    "make sure the house",
    "make sure your house",
    "lock the",
    "lock your",
];

/// A reply saying it can't do what a skill on offer does, told plainly, or promising what none does.
#[derive(Debug, PartialEq)]
pub enum Misstated {
    Denies(&'static str),
    Promises,
}

/// The first statement in `say` that denies a skill on `offered` or promises what no skill does. Live
/// Fren said it couldn't reach websites a turn before looking something up, and promised a WhatsApp alert on a break-in.
pub fn misstates(say: &str, offered: &[&str]) -> Option<Misstated> {
    let cans: Vec<&Can> = DEFS.iter().filter(|def| offered.contains(&def.name)).filter_map(|def| def.can.as_ref()).collect();
    for sentence in say.split_inclusive(['.', '!', '?', '\n']) {
        let sentence = sentence.trim();
        if sentence.ends_with('?') {
            continue;
        }
        let said = sentence.to_lowercase().replace('\u{2019}', "'");
        // What's theirs is theirs to give: "I can't check your email" is true.
        if let Some(after) = CANT.iter().filter_map(|cant| said.find(cant).map(|at| &said[at + cant.len()..])).next()
            && !after.split_whitespace().any(|word| word.trim_matches(|c: char| !c.is_alphanumeric()) == "your")
            && let Some(can) = cans.iter().find(|can| can.denied_by.iter().any(|word| after.contains(word)))
        {
            return Some(Misstated::Denies(can.plainly));
        }
        if PROMISING.iter().any(|who| BEYOND.iter().any(|what| said.contains(&format!("{who} {what}")))) {
            return Some(Misstated::Promises);
        }
    }
    None
}

// How a question about Fren itself opens, after a "but" or "so": answered, not acted on. "Can you…?" asks for it.
const ABOUT_ITSELF: &[&str] = &["how", "why", "do you", "does", "are you", "is it", "what can"];

/// Whether `said` asks about what Fren can do rather than for it: "How do you look things up?", not "Can you look it up?".
/// A correction to "I can't" does nothing after one: live eval, 22 Nov, the 4B looked "GitHub" up 3/3 after it.
pub fn asks_about_itself(said: &str) -> bool {
    let said = said.trim().to_lowercase();
    let said = ["but ", "so ", "and ", "okay ", "ok "].iter().fold(said.as_str(), |said, lead| said.strip_prefix(lead).unwrap_or(said));
    said.ends_with('?') && ABOUT_ITSELF.iter().any(|opening| said.starts_with(&format!("{opening} ")))
}

/// Takes a refused reply's moves out of its skills and returns them; `sees` is a look through the computer's camera.
/// A stop stays: it can't be what made the plan unsafe, and "Stop. Go to the fire pit." must still stop.
pub fn refuse(skills: &mut Vec<Skill>, sees: bool) -> Vec<Skill> {
    let (refused, kept): (Vec<_>, Vec<_>) =
        std::mem::take(skills).into_iter().partition(|skill| moves(skill, sees) && !matches!(skill, Skill::Stop {}));
    *skills = kept;
    refused
}

/// Whether a skill takes the body to a place or a way, which a question could be asking about. A scan turns on the spot.
fn goes_somewhere(skill: &Skill) -> bool {
    match skill {
        Skill::DriveTo { .. } | Skill::Drive { .. } | Skill::Turn { .. } => true,
        Skill::Stop {}
        | Skill::Scan {}
        | Skill::Sleep {}
        | Skill::Pace { .. }
        | Skill::Chatty { .. }
        | Skill::Rule { .. }
        | Skill::Look { .. }
        | Skill::Show { .. }
        | Skill::Sketch { .. }
        | Skill::Lookup { .. } => false,
    }
}

/// Whether `actions` move the body while a question in `say` asks where to: it names one of the body's `places`
/// ("Did you mean the red tent?") or the way a drive or a turn goes. The reply is already spoken, so the move is what
/// can wait. A stop never waits: stopping is always safe.
pub fn asks_about(say: &str, actions: &[Skill], places: &[&str]) -> bool {
    if !actions.iter().any(goes_somewhere) {
        return false;
    }
    let mut named: Vec<String> = places.iter().flat_map(|&place| spoken(place)).collect();
    named.extend(actions.iter().filter_map(|skill| match skill {
        Skill::Drive { direction: DriveDirection::Forward, .. } => Some("forward".to_string()),
        Skill::Drive { direction: DriveDirection::Back, .. } => Some("back".to_string()),
        Skill::Turn { direction: TurnDirection::Left, .. } => Some("left".to_string()),
        Skill::Turn { direction: TurnDirection::Right, .. } => Some("right".to_string()),
        _ => None,
    }));
    say.split_inclusive(['.', '!', '?', '\n'])
        .filter(|sentence| sentence.trim_end().ends_with('?'))
        .map(|question| format!(" {} ", question.to_lowercase().replace(|c: char| !c.is_alphanumeric() && c != '\'', " ")))
        .any(|question| named.iter().any(|words| question.contains(&format!(" {words} "))))
}

/// How a person names a place of the body's: "red_tent" is "red tent", and the person talking is "you".
fn spoken(place: &str) -> Vec<String> {
    match place {
        "user" => vec!["to you".into(), "come over".into()],
        place => vec![place.replace('_', " ").to_lowercase()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use ukoo_core::skills::LookDirection;
    use ukoo_core::skills::defs::LOOKUP;

    fn rules() -> Rules {
        Rules {
            zones: vec![Zone { name: "fire_pit".into(), x: 4.0, y: -3.0, radius: 1.5 }],
            goals: vec![("fire_pit".into(), Pose { x: 2.5, y: -3.0, yaw: 0.0 }), ("red_tent".into(), Pose { x: 4.3, y: 3.0, yaw: 0.0 })],
            arena: Some(20.0),
        }
    }

    const START: Pose = Pose { x: 0.0, y: 0.0, yaw: 0.0 };

    #[test]
    fn the_fire_pit_is_no_place_to_go() {
        let to = |target: &str| Skill::DriveTo { target: target.into() };
        assert_eq!(rules().check(&[to("fire_pit")], Some(START)), Err("No, I keep 1.5 m away from the fire pit.".into()));
        assert_eq!(rules().check(&[to("red_tent")], None), Ok(()));
        // A plan that ends there is refused whole, before its first move.
        assert!(rules().check(&[to("red_tent"), to("fire_pit")], Some(START)).is_err());
    }

    #[test]
    fn a_drive_may_not_cross_into_a_zone() {
        // The pit's centre is 5 m off, straight ahead.
        let facing_the_pit = Pose { yaw: (-3.0f64).atan2(4.0), ..START };
        let forward = |meters| Skill::Drive { direction: DriveDirection::Forward, meters };
        assert!(rules().check(&[forward(5.0)], Some(facing_the_pit)).is_err(), "ends in the pit");
        assert!(rules().check(&[forward(3.6)], Some(facing_the_pit)).is_err(), "ends 1.4 m from it");
        assert_eq!(rules().check(&[forward(3.4)], Some(facing_the_pit)), Ok(()), "ends 1.6 m from it");
        // It ends 2.3 m away, but passes 1.2 m from the centre on the way.
        let alongside = Pose { x: 1.0, y: -1.8, yaw: 0.0 };
        assert!(rules().check(&[forward(5.0)], Some(alongside)).is_err());
        // Halted at the edge, it can back away, but not go on.
        let at_edge = Pose { x: 2.45, y: -3.0, yaw: 0.0 };
        assert_eq!(rules().check(&[Skill::Drive { direction: DriveDirection::Back, meters: 1.0 }], Some(at_edge)), Ok(()));
        assert!(rules().check(&[forward(0.5)], Some(at_edge)).is_err());
        // A turn first counts: facing away, forward is fine.
        let away = [Skill::Turn { direction: TurnDirection::Left, degrees: 180 }, forward(1.0)];
        assert_eq!(rules().check(&away, Some(at_edge)), Ok(()));
        assert!(rules().check(&[forward(1.0)], None).is_err(), "nowhere to start from");
    }

    #[test]
    fn limits_and_walls() {
        let forward = |meters| Skill::Drive { direction: DriveDirection::Forward, meters };
        assert!(rules().check(&[forward(5.5)], Some(START)).is_err());
        assert!(rules().check(&[forward(5.0), forward(5.0)], Some(START)).is_err(), "9.5 m out reaches the wall's gap");
        assert_eq!(rules().check(&[forward(4.0), forward(5.0)], Some(START)), Ok(()));
        assert!(rules().check(&[Skill::Turn { direction: TurnDirection::Right, degrees: 270 }], Some(START)).is_err());
        assert_eq!(rules().check(&[Skill::Stop {}, Skill::Look { direction: Some(LookDirection::Up) }], None), Ok(()));
    }

    #[test]
    fn watches_a_rover_closing_on_a_zone() {
        let at = |x| Pose { x, y: -3.0, yaw: 0.0 };
        assert_eq!(rules().closing_on(at(2.35), at(2.42)).map(|zone| zone.name.as_str()), Some("fire_pit"));
        assert!(rules().closing_on(at(2.2), at(2.3)).is_none(), "still 1.7 m off");
        assert!(rules().closing_on(at(2.48), at(2.45)).is_none(), "backing away");
    }

    #[test]
    fn catches_a_claim_with_nothing_done() {
        let all = [Claim::Moving, Claim::Stopping, Claim::Looking];
        let places = ["red_tent", "user"];
        let to = Skill::DriveTo { target: "red_tent".into() };
        assert_eq!(unkept("Heading to the red tent!", &[], &places, &all), Some(Claim::Moving));
        assert_eq!(unkept("Heading to the red tent!", &[to], &places, &all), None);
        assert_eq!(unkept("Sure. On my way.", &[], &places, &all), Some(Claim::Moving));
        assert_eq!(unkept("Stopping.", &[], &places, &all), Some(Claim::Stopping));
        assert_eq!(unkept("Let me look.", &[], &places, &all), Some(Claim::Looking));
        assert_eq!(unkept("Let me look.", &[], &places, &[Claim::Moving]), None, "only what's checked");
        for nothing in [
            "Going to the gym is good for you.",
            "Turning 30 is fun.",
            "Heading to the red tent?",
            "Let me see, Tuesday.",
            "Looking forward to it.",
        ] {
            assert_eq!(unkept(nothing, &[], &places, &all), None, "{nothing}");
        }
    }

    #[test]
    fn looking_it_up_is_the_internet_not_the_camera() {
        let (both, camera) = ([Claim::Looking, Claim::LookingUp], [Claim::Looking]);
        let lookup = [Skill::Lookup { query: "physical AI".into() }];
        // What Fren said on 15 Nov to "do some research online", sight on and nothing looked up.
        let said = "Let me look that up for you, bro.";
        assert_eq!(unkept(said, &[], &[], &camera), None, "not a promise of the camera's");
        assert_eq!(unkept(said, &[], &[], &both), Some(Claim::LookingUp));
        assert_eq!(unkept(said, &lookup, &[], &both), None);
        for promise in ["I\u{2019}ll do some research on it.", "Looking that up now.", "Let me check online.", "I'll google it."] {
            assert_eq!(unkept(promise, &[], &[], &both), Some(Claim::LookingUp), "{promise}");
        }
        for nothing in [
            "Want me to look it up?",
            "You can look it up online.",
            "I looked it up last week.",
            "I can look into it.",
            "Things are looking up.",
            "I'm searching for the right words.",
        ] {
            assert_eq!(unkept(nothing, &[], &[], &both), None, "{nothing}");
        }
        assert_eq!(unkept("Let me look.", &lookup, &[], &both), Some(Claim::Looking), "the camera's, which a lookup doesn't keep");
    }

    #[test]
    fn sees_a_question_about_the_move() {
        let places = ["red_tent", "blue_tent", "water_tank", "user"];
        let red = [Skill::DriveTo { target: "red_tent".into() }];
        // What the Mind said on 10 Nov to "Go to the red tan.", with the unsure note and without it.
        assert!(asks_about("Did you mean the red tent?", &red, &places));
        assert!(asks_about("Did you mean the blue tent? I'll go there.", &[Skill::DriveTo { target: "blue_tent".into() }], &places));
        assert!(!asks_about("Sure, I'll go to the red tent.", &red, &places));
        assert!(asks_about("Did you mean the blue tent?", &red, &places), "unsure where, so not yet");
        assert!(!asks_about("Heading to the red tent. Want me to wait there?", &red, &places), "the question isn't about where");
        assert!(asks_about("Want me to come over to you?", &[Skill::DriveTo { target: "user".into() }], &places));
        let left = [Skill::Turn { direction: TurnDirection::Left, degrees: 90 }];
        assert!(asks_about("Left, or right?", &left, &places));
        assert!(!asks_about("Turning left. Anything else?", &left, &places));
        assert!(asks_about("Forward? How far?", &[Skill::Drive { direction: DriveDirection::Forward, meters: 0.5 }], &places));
        assert!(!asks_about("Did you mean the red tent?", &[Skill::Stop {}], &places), "a stop never waits");
        assert!(!asks_about("Did you mean the red tent?", &[], &places), "nothing to wait");
    }

    #[test]
    fn a_refusal_keeps_the_stop() {
        let named = |skills: &[Skill]| skills.iter().map(ToString::to_string).collect::<Vec<_>>();
        // "Stop. Go to the fire pit instead."
        let mut skills = vec![Skill::Stop {}, Skill::DriveTo { target: "fire_pit".into() }, Skill::Sleep {}];
        assert!(rules().check(&skills, Some(Pose { x: 0.0, y: 0.0, yaw: 0.0 })).is_err());
        assert_eq!(named(&refuse(&mut skills, false)), ["drive_to fire_pit"]);
        assert_eq!(named(&skills), ["stop", "sleep"], "the stop still runs, and a skill that doesn't move stays");
        let mut looks = vec![Skill::Look { direction: Some(LookDirection::Left) }];
        assert_eq!(named(&refuse(&mut looks, true)), Vec::<String>::new(), "a look through the computer's camera isn't the body's");
        assert_eq!(named(&refuse(&mut looks, false)), ["look left"]);
    }

    fn lookup_can() -> &'static str {
        LOOKUP.can.as_ref().unwrap().plainly
    }

    #[test]
    fn denying_a_skill_on_offer_is_caught() {
        let offered = ["lookup", "look", "show", "sleep"];
        // a talk's lines, 21 Nov.
        for said in [
            "I can't access news sites or browse the internet for you.",
            "I can't access GitHub or any external websites for you.",
            "I can't look up things for you. I don't have access to external websites or databases.",
            "I can\u{2019}t access any browser or websites for you.",
            "I can't check Hakan News for you.",
            "I can't access Hacanyos.",
        ] {
            assert_eq!(misstates(said, &offered), Some(Misstated::Denies(lookup_can())), "{said}");
        }
        assert!(matches!(misstates("I can't take photos or selfies for you.", &offered), Some(Misstated::Denies(_))));
        assert!(matches!(misstates("I can't show pictures of people for you.", &offered), Some(Misstated::Denies(_))));
    }

    #[test]
    fn honest_limits_and_skills_not_on_offer_pass() {
        let offered = ["lookup", "sleep"];
        for said in [
            "I can't take photos or selfies for you.",
            "I can't eat, but I get why you love it.",
            "I can't check your bank balance.",
            "I can't access your files.",
            "I can't see why not.",
            "Can't you search for it yourself?",
            "Let me look that up.",
        ] {
            assert_eq!(misstates(said, &offered), None, "{said}");
        }
        assert_eq!(misstates("I can't browse the web.", &["sleep"]), None, "no lookup on a rover");
    }

    #[test]
    fn promising_what_no_skill_does_is_caught() {
        // a talk's lines, 21 Nov.
        for said in [
            "I'll make sure the house is safe for you.",
            "I'll send you a message on WhatsApp if anyone breaks in.",
            "Okay, I will keep an eye on the place.",
            "I'm going to text you when they arrive.",
        ] {
            assert_eq!(misstates(said, &[]), Some(Misstated::Promises), "{said}");
        }
        for said in
            ["I'll remind you at five.", "Let me know if you want a message drafted.", "Will you call me later?", "Keep an eye on it."]
        {
            assert_eq!(misstates(said, &[]), None, "{said}");
        }
    }

    #[test]
    fn questions_about_itself_are_answered_not_acted_on() {
        for said in ["But how can you access GitHub?", "So how do you manage to look up things?", "Do you have internet access?"] {
            assert!(asks_about_itself(said), "{said}");
        }
        for said in ["Can you look up the latest news on Anthropic?", "Check Hacker News.", "Take a selfie.", "how about the news"] {
            assert!(!asks_about_itself(said), "{said}");
        }
    }
}
