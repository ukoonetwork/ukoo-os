//! Which culture Fren talks in (core's culture.rs), kept as a setting: `ukoo culture [name]`, from the next conversation.

use anyhow::Result;
use ukoo_core::culture::Culture;

use crate::memory::store::Store;

const SETTING: &str = "culture";

/// The culture picked with `ukoo culture`, or the default.
pub fn chosen(store: &Store) -> Result<Culture> {
    Ok(store.setting(SETTING)?.and_then(|name| Culture::named(&name)).unwrap_or_default())
}

/// A culture's name as typed after `ukoo culture`.
pub fn parse(name: &str) -> Result<Culture, String> {
    Culture::named(name).ok_or_else(|| format!("no culture called {name:?}: there's {}", Culture::ALL.map(Culture::name).join(" and ")))
}

/// Picks the culture for the next `ukoo talk` or `ukoo chat`, or lists them with the one in use.
pub fn command(store: &Store, culture: Option<Culture>) -> Result<()> {
    let Some(culture) = culture else {
        let now = chosen(store)?;
        for each in Culture::ALL {
            println!("{} {}", if each == now { "*" } else { " " }, each.name());
        }
        println!("`ukoo culture <name>` picks one, from the next `ukoo talk` or `ukoo chat`.");
        return Ok(());
    };
    store.set_setting(SETTING, culture.name())?;
    println!("The {} culture, from the next `ukoo talk` or `ukoo chat`.", culture.name());
    Ok(())
}
