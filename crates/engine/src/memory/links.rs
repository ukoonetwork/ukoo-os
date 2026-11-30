//! The Memory view's graph: each fact linked to the facts closest to it, by the vectors recall keeps for them.

use std::collections::BTreeMap;

use anyhow::Result;
use ukoo_protocol::Link;

use crate::memory::recall::{dot, unit};
use crate::memory::store::{Store, from_blob};

/// How many of its closest facts each fact links to.
const MOST: usize = 4;
// embeddinggemma scored unrelated facts up to 0.68 (upkeep's ASK_AT), so two facts above this share a subject.
const FLOOR: f32 = 0.7;

/// Links each fact to the MOST closest to it above FLOOR, by the cosine of their vectors, so a fact among the closest of
/// more facts has more links. Each pair once, the lower number first, in order.
pub fn closest(facts: Vec<(i64, Vec<f32>)>) -> Vec<Link> {
    let facts: Vec<(i64, Vec<f32>)> = facts.into_iter().map(|(id, vector)| (id, unit(vector))).collect();
    let mut near = vec![Vec::new(); facts.len()];
    // Every pair once: O(n²) in facts, which is fine for the thousands a memory holds.
    for i in 0..facts.len() {
        for j in i + 1..facts.len() {
            let (a, b) = (&facts[i].1, &facts[j].1);
            // Another embedder's vectors, of another size, don't compare.
            if a.len() != b.len() {
                continue;
            }
            let close = dot(a, b);
            if close > FLOOR {
                keep(&mut near[i], close, j);
                keep(&mut near[j], close, i);
            }
        }
    }
    let mut links = BTreeMap::new();
    for (i, near) in near.into_iter().enumerate() {
        for (close, j) in near {
            let (a, b) = (facts[i].0, facts[j].0);
            links.insert((a.min(b), a.max(b)), close);
        }
    }
    links.into_iter().map(|((a, b), close)| Link { a, b, close }).collect()
}

/// Keeps the fact at `j`, `close` to this one, in `near` if it's among the MOST closest; on a tie the lower `j` stays.
fn keep(near: &mut Vec<(f32, usize)>, close: f32, j: usize) {
    near.push((close, j));
    near.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    near.truncate(MOST);
}

impl Store {
    /// The vectors recall keeps for the facts and rules nothing has replaced, the ones the Memory view lists, by number.
    pub fn fact_vectors(&self) -> Result<Vec<(i64, Vec<f32>)>> {
        let mut stmt =
            self.conn().prepare("SELECT id, embedding FROM facts WHERE replaced_by IS NULL AND embedding IS NOT NULL ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, from_blob(&r.get::<_, Vec<u8>>(1)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vector whose cosine with [1, 0] is `close`, on the `side` of it, 1 or -1.
    fn from_first(close: f32, side: f32) -> Vec<f32> {
        vec![close, side * (1.0 - close * close).sqrt()]
    }

    fn pairs(links: &[Link]) -> Vec<(i64, i64)> {
        links.iter().map(|link| (link.a, link.b)).collect()
    }

    #[test]
    fn facts_on_one_subject_link_and_unrelated_ones_stay_apart() {
        let facts = vec![(31, vec![1.0, 0.0]), (12, from_first(0.72, 1.0)), (40, from_first(0.68, -1.0))];
        let links = closest(facts);
        assert_eq!(pairs(&links), [(12, 31)], "f40 is as close as unrelated facts came; each pair once, the lower number first");
        assert!((links[0].close - 0.72).abs() < 1e-6, "{}", links[0].close);
    }

    #[test]
    fn each_fact_links_to_its_four_closest() {
        let axes = |weights: &[(usize, f32)]| {
            let mut vector = vec![0.0; 7];
            weights.iter().for_each(|&(axis, weight)| vector[axis] = weight);
            vector
        };
        // Five facts on one subject, closer to each other than to a sixth that's near all five, a little less each time.
        let mut facts: Vec<(i64, Vec<f32>)> = (1..=5).map(|i| (20 + i as i64, axes(&[(0, 0.95), (i, 0.31)]))).collect();
        facts.push((30, axes(&[(0, 0.75), (1, 0.44), (2, 0.34), (3, 0.25), (4, 0.15), (5, 0.06), (6, 0.19)])));
        let links = pairs(&closest(facts));
        let with_30: Vec<i64> = links.iter().filter(|(_, b)| *b == 30).map(|(a, _)| *a).collect();
        assert_eq!(with_30, [21, 22, 23, 24], "its fifth closest, f25, has four closer of its own");
        assert_eq!(links.len(), 10 + 4, "the five link to each other");
    }

    #[test]
    fn only_vectors_of_one_size_compare() {
        let facts = vec![(1, vec![1.0, 0.0]), (2, vec![1.0, 0.0, 0.0]), (3, Vec::new()), (4, vec![0.0, 0.0]), (5, vec![2.0, 0.0])];
        assert_eq!(pairs(&closest(facts)), [(1, 5)], "not another embedder's, none at all, or nothing in it");
    }

    #[test]
    fn the_facts_and_rules_the_memory_view_lists_bring_their_vectors() {
        let store = Store::in_memory().unwrap();
        let talk = store.start_conversation(100).unwrap();
        let old = store.add_fact("fact", "Imani is thinking of a trip.", "a trip", talk, 100, &[0.6, 0.8]).unwrap();
        let new = store.add_fact("fact", "Imani is going to Lamu in March.", "Lamu in March", talk, 110, &[0.8, 0.6]).unwrap();
        store.replace_fact(old, new).unwrap();
        let rule = store.add_fact("preference", "Fren keeps answers short.", "keep it short", talk, 120, &[1.0, 0.0]).unwrap();
        assert_eq!(store.fact_vectors().unwrap(), [(new, vec![0.8, 0.6]), (rule, vec![1.0, 0.0])], "not the version it replaced");
    }
}
