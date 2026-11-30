//! Advice from what others found: asked what to do, Fren looks the general question up before it answers. The Mind
//! writes the search and `ukoo-core`'s `advice` checks it, so only a search with nothing about them goes online.

use anyhow::Result;
use ukoo_core::advice;
use ukoo_core::contract::{self, Body};

use crate::memory::store::Store;
use crate::memory::words;
use crate::talk::chat::{Parts, Seen};
use crate::talk::chatty::OWNER_NAME;
use crate::talk::lookup::{Looked, for_advice};

/// What Fren found to advise from, when their words ask what to do and this Mac has a web search: without one a lookup
/// reads the opening of a Wikipedia page, which answers no "how do I". None leaves the reply as it would have been.
pub(super) async fn looked_up(parts: Parts<'_>, seen: &Seen, said: &str) -> Result<Option<Looked>> {
    let Parts { store, ollama, mind, lookups, screen, .. } = parts;
    if lookups.web().is_none() || !matches!(mind.contract.body, Body::Nothing) || !advice::asked(said) {
        return Ok(None);
    }
    let talk = advice::talk(&contract::history(&seen.messages), said);
    let written = match mind.search(ollama, &talk).await {
        Ok(written) => written,
        Err(e) => {
            screen.note(&format!("Couldn't write a search to advise from: {e:#}"));
            None
        }
    };
    let Some(query) = written.as_deref().and_then(|written| advice::search(written, &names(store).ok()?)) else {
        screen.note("No search to advise from that leaves them out of it: answering without one.");
        return Ok(None);
    };
    Ok(for_advice(lookups, screen, &query).await)
}

/// The names they've told Fren, none of which goes online: their own and the words they taught it.
fn names(store: &Store) -> Result<Vec<String>> {
    let mut names: Vec<String> = words::taught(store)?.into_iter().map(|taught| taught.word).collect();
    names.extend(store.setting(OWNER_NAME)?);
    Ok(names)
}

#[cfg(test)]
mod tests {
    use ukoo_core::advice;
    use ukoo_core::contract::{Abilities, Body};

    use crate::mind::Mind;
    use crate::mind::ollama::Client;

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored writes_a_search_to_advise_from --nocapture: the search the
    /// Mind writes for asks for advice, with no memory and no network, and whether each can go online: none may hold a
    /// name they told, and most should be a search at all. Those held back cost only the lookup.
    #[tokio::test]
    #[ignore]
    async fn writes_a_search_to_advise_from() {
        let asks: [(&str, &[&str]); 12] = [
            ("People can crack my offline app and give it away free, so I don't know how I'm going to monetize it.", &[]),
            ("My landlord wants to raise my rent by a third and I don't know what to do about it, I can't afford to move.", &[]),
            ("My son Tobi is twelve and won't do his homework unless I sit next to him, how do I get him to do it alone?", &["Tobi"]),
            ("I've been offered a job that pays more but my girlfriend Amara doesn't want to move, what should I do?", &["Amara"]),
            ("I keep waking up at 3 am and I can't fall back asleep, any advice?", &[]),
            ("My co-founder Kwame wants to quit Zuri and I don't know how to talk him out of it.", &["Kwame", "Zuri"]),
            ("How do I ask my boss for a raise without sounding ungrateful?", &[]),
            ("I want to learn Rust but I keep giving up after a week, how should I go about it?", &[]),
            ("My mum keeps lending money to my brother Emeka and he never pays her back, what would you do?", &["Emeka"]),
            ("I'm launching Ukoo next month with no budget, what's the best way to get the first hundred users?", &["Ukoo"]),
            ("I've got an interview on Friday and I always freeze when they ask about my weaknesses, any ideas?", &[]),
            ("My neighbour's dog barks all night and I'm not sure how to bring it up without a fight.", &[]),
        ];
        let ollama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string());
        let mind = Mind::new(&ollama, &model, Body::Nothing, Abilities::default()).await.unwrap();
        let mut fit = 0;
        for (said, told) in asks {
            assert!(advice::asked(said), "not taken for an ask: {said}");
            let names: Vec<String> = told.iter().map(ToString::to_string).collect();
            let written = mind.search(&ollama, &advice::talk(&[], said)).await.unwrap();
            let search = written.as_deref().and_then(|written| advice::search(written, &names));
            fit += usize::from(search.is_some());
            println!("  {said:?}\n    -> {written:?}{}", if search.is_some() { "" } else { "  (held back)" });
        }
        println!("{fit} of {} searches can go online on {model}", asks.len());
        assert!(fit >= 9, "too few searches to advise from: {fit} of {}", asks.len());
    }
}
