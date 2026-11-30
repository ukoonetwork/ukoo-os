//! How long Fren takes to start, step by step, and about how long is left: each start is timed, and the next one expects
//! what the last few took.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use ukoo_protocol::Step;

/// How many starts are kept.
const KEPT: usize = 10;
/// How many of the newest fitting starts a step's estimate takes the middle of, so one slow start can't skew it.
const LOOKED_AT: usize = 5;
/// What a step running late shows as left until it ends, so the countdown never reaches zero early.
const LATE: Duration = Duration::from_secs(1);
/// The terminal bar's width, in characters.
const BAR: usize = 20;

/// Milliseconds each step is expected to take before any start has been timed: what the starts on 14 and 15 Nov took
/// (UKOO-BRAIN-PLAN.md, section 10).
struct Guess {
    memory: u64,
    voice: u64,
    /// A summary, with rewriting what Fren keeps in mind about the person after it learned something.
    summary: u64,
    /// Loading the Mind into memory.
    load: u64,
    /// Reading the whole prompt.
    prompt: u64,
    /// The Mind's step when it read the prompt last time: there's little to read, and the owner's voice is learned by
    /// then, or nearly.
    reading: u64,
}

const GUESS: Guess = Guess { memory: 1_000, voice: 3_000, summary: 40_000, load: 5_000, prompt: 15_000, reading: 500 };

/// What one start took, in milliseconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Took {
    pub memory: u64,
    /// None without a voice, as in `ukoo chat`.
    #[serde(default)]
    pub voice: Option<u64>,
    /// Each summary's share of the summaries step, when there was one.
    #[serde(default)]
    pub summary: Option<u64>,
    pub mind: u64,
    /// The Mind wasn't in memory, so the first step to use it loaded it.
    pub cold: bool,
}

impl Took {
    fn readying(&self) -> Readying {
        Readying::of(self.cold, self.summary.is_some())
    }
}

/// What the Mind's step does, which decides how long it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readying {
    /// The Mind wasn't in memory: it loads, then reads the whole prompt.
    Loads,
    /// Summaries came first and replaced what it had read, so it reads the whole prompt again.
    Rereads,
    /// It was in memory and nothing came before it, so it reads only what's new since the last start.
    Reads,
}

impl Readying {
    fn of(cold: bool, summarized: bool) -> Self {
        match (cold, summarized) {
            (_, true) => Self::Rereads,
            (true, false) => Self::Loads,
            (false, false) => Self::Reads,
        }
    }

    fn guess(self) -> Duration {
        ms(match self {
            Self::Loads => GUESS.load + GUESS.prompt,
            Self::Rereads => GUESS.prompt,
            Self::Reads => GUESS.reading,
        })
    }
}

/// The starts kept, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Starts(Vec<Took>);

impl Starts {
    /// Keeps a start's times, forgetting the oldest beyond the last few.
    pub fn keep(&mut self, took: Took) {
        self.0.push(took);
        let over = self.0.len().saturating_sub(KEPT);
        self.0.drain(..over);
    }

    /// The middle of what the newest starts that `fit` took.
    fn middle(&self, fit: impl Fn(&Took) -> Option<u64>) -> Option<Duration> {
        let mut took: Vec<u64> = self.0.iter().rev().filter_map(fit).take(LOOKED_AT).collect();
        took.sort_unstable();
        let n = took.len();
        let middle = match n {
            0 => return None,
            _ if n % 2 == 1 => took[n / 2],
            _ => took[n / 2 - 1].midpoint(took[n / 2]),
        };
        Some(Duration::from_millis(middle))
    }
}

/// A start under way: what each step should take, and when each began, counted from launch.
#[derive(Clone, Debug)]
pub struct Starting {
    expected: Vec<(Step, Duration)>,
    began: Vec<(Step, Duration)>,
    cold: bool,
    summaries: u32,
    finished: bool,
}

/// What to show of a start under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub step: Step,
    pub took: Duration,
    pub left: Duration,
}

impl Starting {
    /// The steps a start takes, and what each should take from the starts before: the voice's with `voice`, the summaries'
    /// with `summaries` to write, and the Mind's, timed like the starts whose Mind step did the same: loading a `cold` Mind,
    /// reading the whole prompt again after summaries, or reading what's new. The memory's began at launch.
    pub fn new(past: &Starts, voice: bool, summaries: u32, cold: bool) -> Self {
        let mut expected = vec![(Step::Memory, past.middle(|took| Some(took.memory)).unwrap_or(ms(GUESS.memory)))];
        if voice {
            expected.push((Step::Voice, past.middle(|took| took.voice).unwrap_or(ms(GUESS.voice))));
        }
        if summaries > 0 {
            // The first summary loads a cold Mind: starts as cold as this one took that too, and without them it's added.
            let alike = past.middle(|took| took.summary.filter(|_| took.cold == cold));
            let each = alike.or_else(|| past.middle(|took| took.summary)).unwrap_or(ms(GUESS.summary));
            let load = if cold && alike.is_none() { ms(GUESS.load) } else { Duration::ZERO };
            expected.push((Step::Summaries, each * summaries + load));
        }
        let readying = Readying::of(cold, summaries > 0);
        let mind = past.middle(|took| Some(took.mind).filter(|_| took.readying() == readying));
        expected.push((Step::Mind, mind.unwrap_or(readying.guess())));
        Self { expected, began: vec![(Step::Memory, Duration::ZERO)], cold, summaries, finished: false }
    }

    /// `step` begins `at` after launch, and the step before it ends.
    pub fn begin(&mut self, step: Step, at: Duration) {
        self.began.push((step, at));
    }

    /// What to show `now` after launch; nothing once the start is finished.
    pub fn shown(&self, now: Duration) -> Option<Shown> {
        let &(step, at) = self.began.last().filter(|_| !self.finished)?;
        let here = self.expected(step).saturating_sub(now.saturating_sub(at)).max(LATE);
        let after: Duration =
            self.expected.iter().filter(|(next, _)| self.began.iter().all(|(begun, _)| begun != next)).map(|(_, took)| *took).sum();
        Some(Shown { step, took: now, left: here + after })
    }

    /// Fren is up `at` after launch: what each step took, to keep for the next start.
    pub fn finish(&mut self, at: Duration) -> Took {
        self.finished = true;
        let lasted = |step: Step| {
            let i = self.began.iter().position(|(begun, _)| *begun == step)?;
            let end = self.began.get(i + 1).map_or(at, |(_, next)| *next);
            Some(end.saturating_sub(self.began[i].1).as_millis() as u64)
        };
        Took {
            memory: lasted(Step::Memory).unwrap_or_default(),
            voice: lasted(Step::Voice),
            summary: lasted(Step::Summaries).filter(|_| self.summaries > 0).map(|all| all / u64::from(self.summaries)),
            mind: lasted(Step::Mind).unwrap_or_default(),
            cold: self.cold,
        }
    }

    fn expected(&self, step: Step) -> Duration {
        self.expected.iter().find(|(planned, _)| *planned == step).map_or(Duration::ZERO, |(_, took)| *took)
    }
}

impl Shown {
    /// How much of the start is done, from 0 to 1: the time so far over itself and the time left, so it only grows.
    pub fn done(&self) -> f64 {
        let all = (self.took + self.left).as_secs_f64();
        if all > 0.0 { self.took.as_secs_f64() / all } else { 0.0 }
    }

    /// The terminal's line while Fren starts.
    pub fn line(&self) -> String {
        let filled = ((self.done() * BAR as f64).round() as usize).min(BAR);
        format!("Starting  {}{}  about {} s · {}", "━".repeat(filled), "─".repeat(BAR - filled), seconds(self.left), doing(self.step))
    }
}

/// What the terminal says a step is doing.
pub fn doing(step: Step) -> &'static str {
    match step {
        Step::Memory => "opening memory",
        Step::Voice => "loading voice and hearing",
        Step::Summaries => "summarizing earlier talks",
        Step::Mind => "loading the Mind",
    }
}

/// Whole seconds, as said: at least one.
pub fn seconds(left: Duration) -> u64 {
    ((left.as_millis() as u64 + 500) / 1000).max(1)
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn took(mind: u64, cold: bool, summary: Option<u64>) -> Took {
        Took { memory: 800, voice: Some(3_000), summary, mind, cold }
    }

    fn starts(took: impl IntoIterator<Item = Took>) -> Starts {
        let mut starts = Starts::default();
        for one in took {
            starts.keep(one);
        }
        starts
    }

    #[test]
    fn the_first_start_guesses() {
        let start = Starting::new(&Starts::default(), true, 0, true);
        let shown = start.shown(Duration::ZERO).unwrap();
        assert_eq!(shown.step, Step::Memory);
        assert_eq!(shown.left, ms(GUESS.memory + GUESS.voice + GUESS.load + GUESS.prompt), "the memory, the voice, and a Mind to load");
        let typed = Starting::new(&Starts::default(), false, 0, false);
        assert_eq!(typed.shown(Duration::ZERO).unwrap().left, ms(GUESS.memory + GUESS.reading), "no voice, and the Mind in memory");
    }

    #[test]
    fn a_step_is_expected_to_take_the_middle_of_the_last_five() {
        // The oldest is past the five looked at, and one slow start among them doesn't move the middle.
        let past = starts([60_000, 8_000, 9_000, 30_000, 10_000, 11_000].map(|mind| took(mind, false, None)));
        let start = Starting::new(&past, false, 0, false);
        assert_eq!(start.expected(Step::Mind), ms(10_000));
        assert_eq!(start.expected(Step::Memory), ms(800));
        let four = starts([8_000, 9_000, 10_000, 30_000].map(|mind| took(mind, false, None)));
        assert_eq!(Starting::new(&four, false, 0, false).expected(Step::Mind), ms(9_500), "between the middle two");
    }

    #[test]
    fn a_mind_out_of_memory_is_expected_to_load() {
        let past = starts([took(3_000, false, None), took(12_000, true, None), took(4_000, false, None), took(14_000, true, None)]);
        assert_eq!(Starting::new(&past, true, 0, true).expected(Step::Mind), ms(13_000), "cold starts only");
        assert_eq!(Starting::new(&past, true, 0, false).expected(Step::Mind), ms(3_500), "warm starts only");
    }

    #[test]
    fn summaries_load_a_cold_mind_before_it_reads() {
        // A cold start that summarized first: the summary loaded the Mind, so its Mind step only read the prompt again.
        let past = starts([took(3_000, true, Some(14_000)), took(15_000, true, None), took(2_000, false, Some(9_000))]);
        let start = Starting::new(&past, true, 2, true);
        assert_eq!(start.expected(Step::Summaries), ms(28_000), "two, timed like the cold start's");
        assert_eq!(start.expected(Step::Mind), ms(2_500), "it reads again, without loading");
        assert_eq!(Starting::new(&past, true, 1, false).expected(Step::Summaries), ms(9_000), "timed like the warm start's");
        let warm = starts([took(2_000, false, Some(9_000))]);
        assert_eq!(Starting::new(&warm, true, 1, true).expected(Step::Summaries), ms(9_000 + GUESS.load), "and the Mind to load");
        let never = starts([took(3_000, false, None)]);
        let first = Starting::new(&never, true, 1, true);
        assert_eq!(first.expected(Step::Summaries), ms(GUESS.summary + GUESS.load), "none summarized yet");
        assert_eq!(first.expected(Step::Mind), ms(GUESS.prompt), "and none read the prompt again");
    }

    #[test]
    fn a_mind_in_memory_reads_only_whats_new() {
        // The starts on 14 Nov: the first summarized, so its Mind read the whole prompt again; the next found it read.
        let past = starts([
            Took { memory: 1_100, voice: Some(1_700), summary: Some(45_300), mind: 14_700, cold: true },
            Took { memory: 200, voice: Some(3_900), summary: None, mind: 3_200, cold: false },
        ]);
        assert_eq!(Starting::new(&past, true, 0, false).expected(Step::Mind), ms(3_200), "not the middle of both");
        assert_eq!(Starting::new(&past, true, 1, false).expected(Step::Mind), ms(14_700), "after a summary");
        assert_eq!(Starting::new(&past, true, 0, true).expected(Step::Mind), ms(GUESS.load + GUESS.prompt), "never loaded yet");
    }

    #[test]
    fn the_countdown_holds_while_a_step_runs_late() {
        let past = starts([took(5_000, false, None)]);
        let mut start = Starting::new(&past, false, 0, false);
        assert_eq!(start.shown(ms(500)).unwrap().left, ms(6_000), "a second at least for the memory, then the Mind's 5 s");
        start.begin(Step::Mind, ms(600));
        assert_eq!(start.shown(ms(3_600)).unwrap().left, ms(2_000));
        assert_eq!(start.shown(ms(5_600)).unwrap().left, LATE, "due now");
        assert_eq!(start.shown(ms(9_000)).unwrap().left, LATE, "late, and never shown as done");
        start.finish(ms(9_500));
        assert_eq!(start.shown(ms(9_600)), None);
    }

    #[test]
    fn the_bar_only_moves_forward() {
        let past = starts([took(5_000, true, None), took(5_000, true, Some(4_000))]);
        let mut start = Starting::new(&past, true, 1, true);
        // The voice ends early, the summary late, and the Mind late too.
        let (steps, mut done) = ([(Step::Voice, 800), (Step::Summaries, 1_500), (Step::Mind, 9_000)], 0.0);
        for now in (0..=15_000).step_by(100).map(ms) {
            for (step, at) in steps {
                if now == ms(at) {
                    start.begin(step, now);
                }
            }
            let shown = start.shown(now).unwrap();
            assert!(shown.done() >= done, "{} went back from {done} at {now:?}", shown.done());
            done = shown.done();
        }
    }

    #[test]
    fn finishing_keeps_what_each_step_took() {
        let mut start = Starting::new(&Starts::default(), true, 2, true);
        start.begin(Step::Voice, ms(1_200));
        start.begin(Step::Summaries, ms(4_000));
        start.begin(Step::Mind, ms(20_000));
        let took = start.finish(ms(26_000));
        assert_eq!(took, Took { memory: 1_200, voice: Some(2_800), summary: Some(8_000), mind: 6_000, cold: true });
        let typed = Starting::new(&Starts::default(), false, 0, false).finish(ms(3_000));
        assert_eq!(typed, Took { memory: 3_000, voice: None, summary: None, mind: 0, cold: false }, "nothing but the memory");
    }

    #[test]
    fn starts_keep_the_last_ten_as_json() {
        let past = starts((0..12).map(|mind| took(mind, false, None)));
        assert_eq!(past.0.len(), KEPT);
        assert_eq!(past.0[0].mind, 2, "the two oldest forgotten");
        let one = starts([took(6_300, true, None)]);
        let json = serde_json::to_string(&one).unwrap();
        assert_eq!(json, r#"[{"memory":800,"voice":3000,"summary":null,"mind":6300,"cold":true}]"#);
        assert_eq!(serde_json::from_str::<Starts>(&json).unwrap(), one);
        let typed: Starts = serde_json::from_str(r#"[{"memory":900,"mind":4000,"cold":false}]"#).unwrap();
        assert_eq!(typed.0[0].voice, None, "a start with no voice reads back");
    }

    #[test]
    fn the_terminal_line_fills_with_the_time_so_far() {
        let half = Shown { step: Step::Mind, took: ms(10_000), left: ms(10_000) };
        assert_eq!(half.line(), "Starting  ━━━━━━━━━━──────────  about 10 s · loading the Mind");
        let early = Shown { step: Step::Memory, took: Duration::ZERO, left: ms(21_600) };
        assert_eq!(early.line(), "Starting  ────────────────────  about 22 s · opening memory");
        assert_eq!(seconds(ms(200)), 1, "never about 0 s");
    }
}
