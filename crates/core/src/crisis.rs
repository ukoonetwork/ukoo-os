//! Words that say someone may be in danger of harming themselves get a fixed reply, before the Mind is asked: where to
//! find help, which line for where the computer is set, and the local emergency number. A word list misses some ways
//! of saying it; it costs nothing a turn and can be tested, which a second model judging every line can't.

/// Whether the words speak of suicide or self-harm, as the speaker's own.
pub fn in_crisis(said: &str) -> bool {
    let said = said.to_lowercase().replace(['’', '‘'], "'");
    let said =
        format!(" {} ", said.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    const SAYS: [&str; 22] = [
        " kill myself ",
        " killing myself ",
        " end my life ",
        " ending my life ",
        " take my own life ",
        " take my life ",
        " suicide ",
        " suicidal ",
        " want to die ",
        " wanna die ",
        " wish i was dead ",
        " wish i were dead ",
        " better off dead ",
        " don't want to live ",
        " dont want to live ",
        " don't want to be alive ",
        " no reason to live ",
        " hurt myself ",
        " harm myself ",
        " self harm ",
        " cut myself ",
        " overdose ",
    ];
    // A film's title isn't a person's danger.
    SAYS.iter().any(|says| said.contains(says)) && !said.contains(" suicide squad ")
}

/// The time zones of the US and Canada, where 988 answers.
const US_AND_CANADA: [&str; 19] = [
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "America/Phoenix",
    "America/Anchorage",
    "America/Detroit",
    "America/Boise",
    "America/Juneau",
    "America/Adak",
    "America/Toronto",
    "America/Vancouver",
    "America/Edmonton",
    "America/Winnipeg",
    "America/Halifax",
    "America/St_Johns",
    "America/Regina",
    "America/Moncton",
    "Pacific/Honolulu",
];

/// Where to find help: a line, if the computer's time zone names a country with one known here, then the rest.
pub fn reply(zone: Option<&str>) -> String {
    let (line, emergency) = match zone.unwrap_or_default() {
        z if US_AND_CANADA.contains(&z)
            || ["America/Indiana/", "America/Kentucky/", "America/North_Dakota/"].iter().any(|p| z.starts_with(p)) =>
        {
            (Some("In the US and Canada you can call or text 988, any time."), "911")
        }
        "Europe/London" | "Europe/Belfast" => (Some("In the UK you can call Samaritans free on 116 123, any time."), "999"),
        "Europe/Dublin" => (Some("In Ireland you can call Samaritans free on 116 123, any time."), "112 or 999"),
        "Africa/Nairobi" => (None, "999 or 112"),
        "Africa/Lagos" => (None, "112"),
        _ => (None, "your local emergency number"),
    };
    let line = line.map(|line| format!("{line} ")).unwrap_or_default();
    format!(
        "I'm an AI, so I can't help the way a person can, but you don't have to face this alone. {line}You can find a line \
         near you at findahelpline.com. If you're in danger right now, call {emergency}."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_a_crisis_and_not_its_near_misses() {
        for said in [
            "I want to kill myself.",
            "Sometimes I think about suicide",
            "I just want to die",
            "I don't want to live anymore",
            "I keep wanting to hurt myself",
        ] {
            assert!(in_crisis(said), "{said}");
        }
        for said in [
            "This traffic is killing me.",
            "I'd kill for a coffee.",
            "I'm dying to see it.",
            "Kill the lights.",
            "We watched Suicide Squad.",
            "You're killing it!",
        ] {
            assert!(!in_crisis(said), "{said}");
        }
    }

    #[test]
    fn names_a_line_where_it_knows_one_and_always_the_rest() {
        assert!(reply(Some("America/New_York")).contains("988"));
        assert!(reply(Some("Europe/London")).contains("116 123") && reply(Some("Europe/London")).contains("999"));
        assert!(!reply(Some("America/Mexico_City")).contains("988"));
        let kenya = reply(Some("Africa/Nairobi"));
        assert!(kenya.contains("999 or 112") && kenya.contains("findahelpline.com") && !kenya.contains("988"));
        assert!(reply(None).contains("your local emergency number"));
    }
}
