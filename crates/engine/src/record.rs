//! What a live eval saves, and how a run compares with the one last accepted: the lines whose answer changed, and each
//! skill's misses and wrong moves. Results stay in `~/.ukoo/memory/evals/results`, out of git. A run not finished yet
//! is kept there too, so running the eval again goes on from where it stopped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::{Timestamp, Zoned};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ukoo_core::contract;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Run {
    pub did: Vec<String>,
    pub right: bool,
    pub broke: bool,
}

/// One line said to Fren, what it should do ("" for nothing, "|" between answers that would do), and each run.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Line {
    pub said: String,
    pub want: String,
    pub runs: Vec<Run>,
}

impl Line {
    fn right(&self) -> usize {
        self.runs.iter().filter(|run| run.right).count()
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Results {
    pub eval: String,
    pub mind: String,
    pub contract: String,
    pub commit: String,
    pub at: String,
    /// What the eval was run with besides the Mind (its notes, the time), so a stopped run goes on only in a run like it.
    #[serde(default)]
    pub settings: String,
    pub lines: Vec<Line>,
}

impl Results {
    pub fn new(eval: &str, mind: &str, settings: &str) -> Self {
        Results {
            eval: eval.to_string(),
            mind: mind.to_string(),
            contract: contract::VERSION.to_string(),
            commit: commit(),
            at: Zoned::now().to_string(),
            settings: settings.to_string(),
            lines: Vec::new(),
        }
    }

    /// A run of `eval`: the one left unfinished if it had the same Mind, contract and settings, and a new one if not.
    pub fn start(eval: &str, mind: &str, settings: &str) -> Self {
        if let Some(mut kept) = Results::unfinished_like(eval, mind, settings) {
            println!(
                "going on from the run started {} ({} lines done); delete {} to start over",
                kept.at.get(..16).unwrap_or(&kept.at),
                kept.lines.len(),
                unfinished_file(eval).display()
            );
            let now = commit();
            if kept.commit != now {
                kept.commit = format!("{}, then {now}", kept.commit);
            }
            return kept;
        }
        if let Some(other) = unfinished::<Results>(eval) {
            println!("starting over: the unfinished run had {}, contract {}, {}", other.mind, other.contract, other.settings);
        }
        Results::new(eval, mind, settings)
    }

    /// The unfinished run of `eval`, if it had this Mind, today's contract and these settings.
    pub fn unfinished_like(eval: &str, mind: &str, settings: &str) -> Option<Results> {
        unfinished::<Results>(eval).filter(|kept| kept.like(mind, settings))
    }

    fn like(&self, mind: &str, settings: &str) -> bool {
        (self.mind.as_str(), self.contract.as_str(), self.settings.as_str()) == (mind, contract::VERSION, settings)
    }

    /// Keeps the run as far as it has got (`keep`).
    pub fn keep(&self) {
        keep(&self.eval, self);
    }

    pub fn right(&self) -> (usize, usize) {
        (self.lines.iter().map(Line::right).sum(), self.lines.iter().map(|line| line.runs.len()).sum())
    }

    /// Saves the run, and makes it the accepted one with UKOO_ACCEPT=on; then says how it compares.
    pub fn save_and_compare(&self) -> String {
        let saved = save(&self.eval, &serde_json::to_string_pretty(self).unwrap());
        finished(&self.eval);
        let mut report = format!("saved to {}\n", saved.file.display());
        match saved.before.and_then(|text| serde_json::from_str::<Results>(&text).ok()) {
            Some(before) => report.push_str(&compare(&before, self)),
            None => report.push_str("no accepted run to compare with\n"),
        }
        if let Some(accepted) = saved.accepted {
            report.push_str(&format!("accepted: {}\n", accepted.display()));
        }
        report.push_str(&skills_report(self));
        report
    }
}

/// Where a run was saved, the run accepted before it, and where it was accepted if it now is.
pub struct Saved {
    pub file: PathBuf,
    pub before: Option<String>,
    pub accepted: Option<PathBuf>,
}

/// Saves a run of `eval`, and makes it the accepted one with UKOO_ACCEPT=on.
pub fn save(eval: &str, text: &str) -> Saved {
    let dir = results_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{eval}-{}.json", Timestamp::now().as_second()));
    std::fs::write(&file, text).unwrap();
    let accepted = dir.join(format!("{eval}-accepted.json"));
    let before = std::fs::read_to_string(&accepted).ok();
    let accept = std::env::var("UKOO_ACCEPT").is_ok_and(|on| on == "on");
    if accept {
        std::fs::write(&accepted, text).unwrap();
    }
    Saved { file, before, accepted: accept.then_some(accepted) }
}

/// Each measure's range over a build's runs against the accepted runs' range. Runs of one build vary, so a measure has
/// moved only when the two ranges don't overlap.
pub fn compare_ranges(before: &[Value], now: &[Value]) -> String {
    let range = |runs: &[Value], measure: &str| {
        let values: Vec<u64> = runs.iter().filter_map(|run| run[measure].as_u64()).collect();
        Some((*values.iter().min()?, *values.iter().max()?))
    };
    let span = |(low, high): (u64, u64)| if low == high { low.to_string() } else { format!("{low}–{high}") };
    let Some(measures) = now.first().and_then(Value::as_object) else { return String::new() };
    let mut report = String::new();
    for measure in measures.keys() {
        let (Some(is), Some(was)) = (range(now, measure), range(before, measure)) else { continue };
        let moved = if is.1 < was.0 {
            "  lower"
        } else if is.0 > was.1 {
            "  higher"
        } else {
            ""
        };
        report.push_str(&format!("  {measure}: {} (accepted {}){moved}\n", span(is), span(was)));
    }
    report
}

fn results_dir() -> PathBuf {
    crate::memory_folder().join("evals/results")
}

fn unfinished_file(eval: &str) -> PathBuf {
    results_dir().join(format!("{eval}-partial.json"))
}

/// The run of `eval` kept by `keep` and not finished, if there is one.
pub fn unfinished<T: DeserializeOwned>(eval: &str) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(unfinished_file(eval)).ok()?).ok()
}

/// Keeps a run of `eval` as far as it has got, so running it again goes on from here. Written beside it and moved into
/// place, so a run stopped mid-write still has the last whole one.
pub fn keep<T: Serialize>(eval: &str, run: &T) {
    std::fs::create_dir_all(results_dir()).unwrap();
    let file = unfinished_file(eval);
    let writing = file.with_extension("json.writing");
    std::fs::write(&writing, serde_json::to_string_pretty(run).unwrap()).unwrap();
    std::fs::rename(&writing, &file).unwrap();
}

/// Forgets the unfinished run of `eval`, once it's saved whole.
pub fn finished(eval: &str) {
    let _ = std::fs::remove_file(unfinished_file(eval));
}

/// The commit the engine was built from, marked when the tree had changes. On a rented GPU, which gets the code without
/// git, `pod.sh` says it in UKOO_COMMIT.
pub fn commit() -> String {
    if let Ok(commit) = std::env::var("UKOO_COMMIT") {
        return commit;
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let head = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_default();
    let changed = git(&["status", "--porcelain"]).is_some_and(|status| !status.is_empty());
    if changed { format!("{head}+changes") } else { head }
}

/// The lines whose number of right runs changed, against the accepted run.
pub fn compare(before: &Results, now: &Results) -> String {
    let (was, of_was) = before.right();
    let (is, of_is) = now.right();
    let mut report = format!(
        "against the accepted run ({}, {}, {}, {}): {was}/{of_was} -> {is}/{of_is}\n",
        before.mind,
        before.contract,
        before.commit,
        before.at.get(..10).unwrap_or(&before.at)
    );
    let earlier: BTreeMap<&str, &Line> = before.lines.iter().map(|line| (line.said.as_str(), line)).collect();
    for line in &now.lines {
        match earlier.get(line.said.as_str()) {
            Some(old) if old.right() != line.right() => report.push_str(&format!(
                "  {} \"{}\": {}/{} -> {}/{} (want {:?}, did {:?})\n",
                if line.right() > old.right() { "better" } else { "worse " },
                line.said,
                old.right(),
                old.runs.len(),
                line.right(),
                line.runs.len(),
                line.want,
                line.runs.iter().map(|run| run.did.join(" + ")).collect::<Vec<_>>()
            )),
            Some(_) => {}
            None => report.push_str(&format!("  new \"{}\": {}/{}\n", line.said, line.right(), line.runs.len())),
        }
    }
    report
}

/// Per skill, how often it was missed where wanted and chosen where it wasn't.
pub fn by_skill(results: &Results) -> BTreeMap<String, (usize, usize)> {
    let mut skills: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for line in &results.lines {
        let wanted: Vec<&str> = line.want.split('|').filter_map(|want| want.split_whitespace().next()).collect();
        for run in line.runs.iter().filter(|run| !run.right) {
            let chose: Vec<&str> = run.did.iter().filter_map(|did| did.split_whitespace().next()).collect();
            if let Some(first) = wanted.first() {
                skills.entry(first.to_string()).or_default().0 += 1;
            }
            for skill in chose.iter().filter(|skill| !wanted.contains(skill)) {
                skills.entry(skill.to_string()).or_default().1 += 1;
            }
        }
    }
    skills
}

fn skills_report(results: &Results) -> String {
    let skills = by_skill(results);
    if skills.is_empty() {
        return "no skill missed or chosen wrongly\n".to_string();
    }
    let lines: Vec<String> =
        skills.iter().map(|(skill, (missed, wrong))| format!("  {skill}: missed {missed}, chosen wrongly {wrong}")).collect();
    format!("by skill:\n{}\n", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_compares_line_by_line_with_the_accepted_one() {
        let run = |did: &[&str], right| Run { did: did.iter().map(ToString::to_string).collect(), right, broke: false };
        let line = |said: &str, want: &str, runs: Vec<Run>| Line { said: said.into(), want: want.into(), runs };
        let results = |lines| Results {
            eval: "e".into(),
            mind: "m".into(),
            contract: "v".into(),
            commit: "c".into(),
            at: "2026-11-12T10:00".into(),
            settings: String::new(),
            lines,
        };
        let before = results(vec![
            line("Show me Nairobi.", "show map", vec![run(&["show map Nairobi"], true), run(&[], false)]),
            line("Look, I'm tired.", "", vec![run(&[], true), run(&[], true)]),
        ]);
        let now = results(vec![
            line("Show me Nairobi.", "show map", vec![run(&["show map Nairobi"], true), run(&["show map Nairobi"], true)]),
            line("Look, I'm tired.", "", vec![run(&["look"], false), run(&[], true)]),
            line("Hi.", "", vec![run(&[], true)]),
        ]);
        let report = compare(&before, &now);
        assert!(report.contains("3/4 -> 4/5"));
        assert!(report.contains("better \"Show me Nairobi.\": 1/2 -> 2/2"));
        assert!(report.contains("worse  \"Look, I'm tired.\": 2/2 -> 1/2"));
        assert!(report.contains("new \"Hi.\": 1/1"));
        assert_eq!(by_skill(&now).get("look"), Some(&(0, 1)), "chosen where nothing was wanted");
        assert_eq!(by_skill(&before).get("show"), Some(&(1, 0)), "missed where it was wanted");
    }

    #[test]
    fn a_stopped_run_goes_on_only_as_one_like_it() {
        let kept = |contract: &str| Results {
            eval: "e".into(),
            mind: "qwen3:14b".into(),
            contract: contract.into(),
            commit: "c".into(),
            at: "t".into(),
            settings: "chatty note off".into(),
            lines: Vec::new(),
        };
        assert!(kept(contract::VERSION).like("qwen3:14b", "chatty note off"));
        assert!(!kept(contract::VERSION).like("qwen3:8b", "chatty note off"));
        assert!(!kept(contract::VERSION).like("qwen3:14b", "chatty note on"));
        assert!(!kept("v1.0").like("qwen3:14b", "chatty note off"), "an older contract");
    }

    #[test]
    fn a_measure_moves_only_when_its_range_clears_the_accepted_one() {
        let runs = |scores: &[(u64, u64)]| {
            scores.iter().map(|(words, asks)| serde_json::json!({ "words": words, "asks": asks })).collect::<Vec<_>>()
        };
        let report = compare_ranges(&runs(&[(25, 9), (36, 13)]), &runs(&[(15, 9), (18, 10)]));
        assert!(report.contains("  words: 15–18 (accepted 25–36)  lower\n"));
        assert!(report.contains("  asks: 9–10 (accepted 9–13)\n"), "overlapping ranges haven't moved");
        assert_eq!(compare_ranges(&runs(&[(25, 9)]), &[]), "");
    }
}
