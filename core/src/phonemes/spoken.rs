//! Numbers, amounts, times and a few symbols as the words a voice says for them, before the words become sounds:
//! "$5.50" is "five dollars and fifty cents", "3:30pm" is "three thirty p m", "the 1990s" is "the nineteen nineties".

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const SCALES: [&str; 7] = ["", "thousand", "million", "billion", "trillion", "quadrillion", "quintillion"];

/// Money: its symbol, then one, many, a hundredth and hundredths.
const MONEY: &[(&str, [&str; 4])] = &[
    ("$", ["dollar", "dollars", "cent", "cents"]),
    ("£", ["pound", "pounds", "penny", "pence"]),
    ("€", ["euro", "euros", "cent", "cents"]),
    ("₦", ["naira", "naira", "kobo", "kobo"]),
    ("₹", ["rupee", "rupees", "paisa", "paise"]),
    ("¥", ["yen", "yen", "sen", "sen"]),
    ("GH₵", ["cedi", "cedis", "pesewa", "pesewas"]),
    ("₵", ["cedi", "cedis", "pesewa", "pesewas"]),
    ("KSh", ["shilling", "shillings", "cent", "cents"]),
    ("Ksh", ["shilling", "shillings", "cent", "cents"]),
];

/// Units after a number: written, one, many.
const UNITS: &[(&str, &str, &str)] = &[
    ("km/h", "kilometer per hour", "kilometers per hour"),
    ("kph", "kilometer per hour", "kilometers per hour"),
    ("mph", "mile per hour", "miles per hour"),
    ("km", "kilometer", "kilometers"),
    ("cm", "centimeter", "centimeters"),
    ("mm", "millimeter", "millimeters"),
    ("kg", "kilogram", "kilograms"),
    ("g", "gram", "grams"),
    ("mg", "milligram", "milligrams"),
    ("lb", "pound", "pounds"),
    ("lbs", "pound", "pounds"),
    ("oz", "ounce", "ounces"),
    ("ft", "foot", "feet"),
    ("ml", "milliliter", "milliliters"),
    ("kWh", "kilowatt hour", "kilowatt hours"),
    ("kW", "kilowatt", "kilowatts"),
    ("W", "watt", "watts"),
    ("GHz", "gigahertz", "gigahertz"),
    ("MHz", "megahertz", "megahertz"),
    ("Hz", "hertz", "hertz"),
    ("GB", "gigabyte", "gigabytes"),
    ("MB", "megabyte", "megabytes"),
    ("TB", "terabyte", "terabytes"),
    ("KB", "kilobyte", "kilobytes"),
    ("hrs", "hour", "hours"),
    ("hr", "hour", "hours"),
    ("mins", "minute", "minutes"),
    ("min", "minute", "minutes"),
    ("secs", "second", "seconds"),
    ("sec", "second", "seconds"),
    ("°C", "degree Celsius", "degrees Celsius"),
    ("°F", "degree Fahrenheit", "degrees Fahrenheit"),
    ("°", "degree", "degrees"),
];

/// Written short, said in full: only those a dot ends or that can't be read as a word.
const SHORT: &[(&str, &str)] = &[
    ("e.g.", "for example"),
    ("i.e.", "that is"),
    ("etc.", "et cetera"),
    ("vs.", "versus"),
    ("vs", "versus"),
    ("approx.", "approximately"),
    ("Mt.", "Mount"),
    ("w/", "with"),
    ("w/o", "without"),
];

/// `text` with its numbers, amounts, times, units and symbols written as words, its other words as they were.
pub fn spoken(text: &str) -> String {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let (mut lead, core, mut tail) = parts(tokens[i]);
        let next = tokens.get(i + 1).map(|next| parts(next));
        let next_word = next.and_then(|(lead, core, _)| lead.is_empty().then_some(core));
        if let Some(full) = abbreviation(core, next_word)
            && tail.starts_with('.')
        {
            // Its dot ends the sentence only when nothing follows.
            let tail = if i + 1 < tokens.len() { &tail[1..] } else { tail };
            out.push(format!("{lead}{full}{tail}"));
            i += 1;
            continue;
        }
        if core.starts_with(|c: char| c.is_ascii_digit()) {
            lead = lead.trim_end_matches(['\'', '\u{2019}']);
        }
        if single_letters(core) && i + 1 == tokens.len() && tail.is_empty() {
            tail = ".";
        }
        let (said, used_next) = word(core, next_word);
        if used_next {
            let (_, _, next_tail) = next.unwrap_or(("", "", ""));
            out.push(format!("{lead}{said}{next_tail}"));
            i += 2;
        } else {
            out.push(format!("{lead}{said}{tail}"));
            i += 1;
        }
    }
    out.join(" ")
}

/// A short form whose dot doesn't end a sentence, said in full: "Dr." before a name is "Doctor", "No." before a number
/// "number", "St." "Saint" before a name and "Street" after one.
fn abbreviation(core: &str, next: Option<&str>) -> Option<&'static str> {
    let next_is_name = next.is_some_and(|next| next.starts_with(char::is_uppercase));
    Some(match core {
        "Mr" => "Mister",
        "Mrs" => "Missus",
        "Ms" => "Miz",
        "Dr" => "Doctor",
        "Prof" => "Professor",
        "Jr" => "Junior",
        "Sr" => "Senior",
        "St" if next_is_name => "Saint",
        "St" => "Street",
        "Mt" => "Mount",
        "Ave" => "Avenue",
        "Rd" => "Road",
        "Gen" => "General",
        "Capt" => "Captain",
        "Sgt" => "Sergeant",
        "Rev" => "Reverend",
        "No" | "no" if next.is_some_and(|next| next.starts_with(|c: char| c.is_ascii_digit())) => "number",
        "vs" => "versus",
        "approx" => "approximately",
        _ => return None,
    })
}

/// A token as the punctuation before it, the word, and the punctuation after it: "(£5.50)," is "(", "£5.50", "),".
fn parts(token: &str) -> (&str, &str, &str) {
    let keeps_front =
        |c: char| c.is_alphanumeric() || MONEY.iter().any(|(symbol, _)| symbol.starts_with(c)) || matches!(c, '#' | '-' | '+' | '&' | '@');
    let start = token.find(keeps_front).unwrap_or(token.len());
    let rest = &token[start..];
    let keeps_back = |c: char| c.is_alphanumeric() || matches!(c, '%' | '°' | '&' | '/');
    let end = rest.rfind(keeps_back).map_or(0, |at| at + rest[at..].chars().next().map_or(1, char::len_utf8));
    // A dot that ends a short form belongs to it: "e.g." keeps its last dot, "five." doesn't.
    let mut end = end;
    if let Some(short) = SHORT.iter().map(|(short, _)| *short).find(|short| short.ends_with('.') && rest.starts_with(short)) {
        end = end.max(short.len());
    }
    if rest.len() > end && rest[..end].contains('.') && rest[end..].starts_with('.') && single_letters(&rest[..end + 1]) {
        end += 1;
    }
    (&token[..start], &rest[..end], &rest[end..])
}

/// One word as said, and whether it took the next word with it ("3:30 pm", "$2 million", "5 km").
fn word(core: &str, next: Option<&str>) -> (String, bool) {
    if core.is_empty() {
        return (String::new(), false);
    }
    if let Some(amount) = next.filter(|next| next.starts_with(|c: char| c.is_ascii_digit()))
        && MONEY.iter().any(|(symbol, _)| *symbol == core)
        && let Some((said, _)) = money(&format!("{core}{amount}"), None)
    {
        return (said, true);
    }
    if let Some((_, full)) = SHORT.iter().find(|(short, _)| *short == core) {
        return (full.to_string(), false);
    }
    if !core.chars().any(|c| c.is_ascii_digit()) {
        return (symbols(core), false);
    }
    if let Some(said) = money(core, next) {
        return said;
    }
    if let Some(said) = time(core, next) {
        return said;
    }
    if let Some(said) = with_unit(core, next) {
        return said;
    }
    (number_word(core), false)
}

/// A word with no digits: "&" and "+" said, dotted letters ("U.S.") one at a time, and a web address's dots said.
fn symbols(core: &str) -> String {
    match core {
        "&" => return "and".to_string(),
        "+" => return "plus".to_string(),
        "=" => return "equals".to_string(),
        "@" => return "at".to_string(),
        "%" => return "percent".to_string(),
        "#" => return "number".to_string(),
        _ => {}
    }
    if single_letters(core) {
        return core.split('.').filter(|letter| !letter.is_empty()).collect::<Vec<_>>().join(" ");
    }
    let core = core.replace('&', " and ");
    let mut said = String::new();
    let chars: Vec<char> = core.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let between_letters = i > 0 && i + 1 < chars.len() && chars[i - 1].is_alphanumeric() && chars[i + 1].is_alphanumeric();
        match c {
            '.' if between_letters => said.push_str(" dot "),
            '@' if between_letters => said.push_str(" at "),
            '/' => said.push(' '),
            '_' => said.push(' '),
            _ => said.push(c),
        }
    }
    if said.contains(" dot ") {
        said = said.split(' ').map(|piece| if piece.eq_ignore_ascii_case("www") { "W W W" } else { piece }).collect::<Vec<_>>().join(" ");
        if let Some(rest) = said.strip_prefix("https://").or_else(|| said.strip_prefix("http://")) {
            said = rest.to_string();
        }
    }
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `word` is letters each followed by a dot: "U.S.", "a.m.".
fn single_letters(word: &str) -> bool {
    let pieces: Vec<&str> = word.split('.').collect();
    pieces.len() >= 3
        && pieces.last() == Some(&"")
        && pieces[..pieces.len() - 1].iter().all(|piece| piece.chars().count() == 1 && piece.chars().all(char::is_alphabetic))
}

/// An amount of money: "$5", "$5.50", "£1,200", "₦500", "$1.5 million", "$5k".
fn money(core: &str, next: Option<&str>) -> Option<(String, bool)> {
    let (symbol, [one, many, cent, cents]) = MONEY.iter().find(|(symbol, _)| core.starts_with(symbol))?;
    let amount = core[symbol.len()..].trim_start();
    let (amount, suffix) = split_suffix(amount);
    let scale = match suffix.to_ascii_lowercase().as_str() {
        "" => None,
        "k" => Some("thousand"),
        "m" | "mn" => Some("million"),
        "b" | "bn" => Some("billion"),
        "t" | "tn" => Some("trillion"),
        _ => return None,
    };
    let from_next = next.filter(|next| scale.is_none() && matches!(*next, "thousand" | "million" | "billion" | "trillion"));
    if let Some(scale) = scale.or(from_next) {
        return Some((format!("{} {scale} {many}", decimal(amount)?), from_next.is_some()));
    }
    if !amount.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let digits = amount.replace(',', "");
    let (whole, part) = digits.split_once('.').unwrap_or((&digits, ""));
    let whole: u64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    if !valid_thousands(amount.split('.').next().unwrap_or("")) {
        return None;
    }
    let hundredths: u64 = match part.len() {
        0 => 0,
        1 => part.parse::<u64>().ok()? * 10,
        2 => part.parse().ok()?,
        _ => return Some((format!("{} {many}", decimal(amount)?), false)),
    };
    let mut said = Vec::new();
    if whole > 0 || hundredths == 0 {
        said.push(format!("{} {}", cardinal(whole), if whole == 1 { one } else { many }));
    }
    if hundredths > 0 {
        if whole > 0 {
            said.push("and".to_string());
        }
        said.push(format!("{} {}", cardinal(hundredths), if hundredths == 1 { cent } else { cents }));
    }
    Some((said.join(" "), false))
}

/// The time of day: "3:30" is "three thirty", "10:05" "ten oh five", "3:00pm" "three p m", "7am" "seven a m".
fn time(core: &str, next: Option<&str>) -> Option<(String, bool)> {
    let lower = core.to_ascii_lowercase();
    let (clock, marker) = ["a.m.", "p.m.", "am", "pm"]
        .iter()
        .find_map(|marker| lower.strip_suffix(marker).map(|clock| (clock, Some(*marker))))
        .unwrap_or((lower.as_str(), None));
    let next_marker =
        next.map(str::to_ascii_lowercase).filter(|next| marker.is_none() && matches!(next.as_str(), "am" | "pm" | "a.m." | "p.m."));
    let marker = marker.map(str::to_string).or(next_marker.clone());
    let (hour, minute) = match clock.split_once(':') {
        Some((hour, minute)) => (hour, Some(minute)),
        None if marker.is_some() => (clock, None),
        None => return None,
    };
    if hour.is_empty() || hour.len() > 2 || !hour.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let hour: u64 = hour.parse().ok()?;
    let minute: Option<u64> = match minute {
        Some(minute) if minute.len() == 2 && minute.chars().all(|c| c.is_ascii_digit()) => Some(minute.parse().ok()?),
        Some(_) => return None,
        None => None,
    };
    if hour > 23 || minute.is_some_and(|minute| minute > 59) || (marker.is_some() && !(1..=12).contains(&hour)) {
        return None;
    }
    let mut said = cardinal(hour);
    match minute {
        Some(0) if marker.is_none() => said.push_str(" o'clock"),
        Some(0) | None => {}
        Some(minute) if minute < 10 => said.push_str(&format!(" oh {}", ONES[minute as usize])),
        Some(minute) => said.push_str(&format!(" {}", tens(minute as usize))),
    }
    if let Some(marker) = &marker {
        said.push_str(if marker.starts_with('a') { " A M" } else { " P M" });
    }
    Some((said, next_marker.is_some()))
}

/// A number with its unit: "5km" or "5 km" is "five kilometers", "1kg" "one kilogram", "20°C" "twenty degrees Celsius".
fn with_unit(core: &str, next: Option<&str>) -> Option<(String, bool)> {
    let attached = UNITS.iter().find_map(|(unit, one, many)| {
        let amount = core.strip_suffix(unit)?;
        (!amount.is_empty() && amount.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-'))).then_some((amount, *one, *many))
    });
    let (amount, one, many, used_next) = match attached {
        Some((amount, one, many)) => (amount, one, many, false),
        None => {
            let next = next?;
            let (_, one, many) = UNITS.iter().find(|(unit, ..)| *unit == next && unit.len() > 1)?;
            if !core.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
                return None;
            }
            (core, *one, *many, true)
        }
    };
    let number = number_word(amount);
    let unit = if amount == "1" { one } else { many };
    Some((format!("{number} {unit}"), used_next))
}

/// Any other word with digits in it: a whole number, a decimal, a year, an ordinal, a decade, a percentage, a range, a
/// fraction, a long number said digit by digit, or letters and digits together ("Qwen3", "4B", "COVID-19").
fn number_word(core: &str) -> String {
    if let Some(start) = core.strip_prefix('#') {
        return format!("number {}", number_word(start));
    }
    if let Some(percent) = core.strip_suffix('%') {
        return format!("{} percent", number_word(percent));
    }
    if let Some(rest) = core.strip_prefix('-').filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit())) {
        return format!("minus {}", number_word(rest));
    }
    if let Some(rest) = core.strip_prefix('+').filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit())) {
        return format!("plus {}", digits(&rest.replace(['-', ' '], "")));
    }
    for dash in ['-', '–'] {
        if let Some((from, to)) = core.split_once(dash)
            && is_number(from)
            && is_number(to)
        {
            return format!("{} to {}", number_word(from), number_word(to));
        }
    }
    if let Some((top, bottom)) = core.split_once('/')
        && is_whole(top)
        && is_whole(bottom)
    {
        return fraction(top, bottom);
    }
    if is_number(core) {
        return plain(core);
    }
    let (number, suffix) = split_suffix(core.trim_start_matches('\''));
    if is_whole(number) {
        let n: u64 = number.parse().unwrap_or(0);
        match suffix.to_ascii_lowercase().as_str() {
            "st" | "nd" | "rd" | "th" => return ordinal(&cardinal(n)),
            "s" | "'s" if number.len() == 4 && n.is_multiple_of(10) => return plural(&year(n)),
            "s" | "'s" if number.len() == 2 && n.is_multiple_of(10) && n >= 20 => return plural(TENS[n as usize / 10]),
            "k" => return format!("{} thousand", cardinal(n)),
            _ => {}
        }
    }
    letters_and_digits(core)
}

/// Letters and digits apart, each said its own way: "Qwen3" is "Qwen three", "4B" "four B", "COVID-19" "COVID nineteen".
fn letters_and_digits(core: &str) -> String {
    let mut pieces: Vec<String> = Vec::new();
    let mut run = String::new();
    let mut run_digits = false;
    let flush = |run: &mut String, digits: bool, pieces: &mut Vec<String>| {
        if run.chars().any(char::is_alphanumeric) {
            pieces.push(if digits { plain(run) } else { symbols(run) });
        }
        run.clear();
    };
    for c in core.chars() {
        let digit = c.is_ascii_digit() || (run_digits && c == '.' && !run.is_empty());
        if c == '-' || c == '_' {
            flush(&mut run, run_digits, &mut pieces);
            continue;
        }
        if digit != run_digits {
            flush(&mut run, run_digits, &mut pieces);
            run_digits = digit;
        }
        run.push(c);
    }
    let trailing_dot = run_digits && run.ends_with('.');
    if trailing_dot {
        run.pop();
    }
    flush(&mut run, run_digits, &mut pieces);
    pieces.join(" ")
}

/// A number with only digits, commas and dots: "42", "1,000", "2.5", "1905", "0712 345".
fn plain(core: &str) -> String {
    let core = core.trim_end_matches('.');
    if core.matches('.').count() > 1 {
        return core.split('.').map(plain).collect::<Vec<_>>().join(" point ");
    }
    if core.contains('.') {
        return decimal(core).unwrap_or_else(|| digits(core));
    }
    if core.contains(',') {
        return if valid_thousands(core) {
            cardinal(core.replace(',', "").parse().unwrap_or(0))
        } else {
            core.split(',').map(plain).collect::<Vec<_>>().join(", ")
        };
    }
    if core.starts_with('0') && core.len() > 1 || core.len() > 6 {
        return digits(core);
    }
    let n: u64 = core.parse().unwrap_or(0);
    if core.len() == 4 { year(n) } else { cardinal(n) }
}

fn is_whole(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// Digits with at most commas between thousands and one decimal dot, or several dots ("2.0.3").
fn is_number(text: &str) -> bool {
    !text.is_empty()
        && text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'))
        && !text.contains(",,")
        && !text.contains("..")
}

/// Commas only between groups of three: "1,000,000" but not "1,2,3".
fn valid_thousands(text: &str) -> bool {
    let groups: Vec<&str> = text.split(',').collect();
    groups.len() == 1
        || (!groups[0].is_empty()
            && groups[0].len() <= 3
            && groups[1..].iter().all(|group| group.len() == 3)
            && groups.iter().all(|group| is_whole(group)))
}

/// The digits of `text` one at a time: "0712" is "zero seven one two".
fn digits(text: &str) -> String {
    text.chars().filter_map(|c| c.to_digit(10)).map(|d| ONES[d as usize]).collect::<Vec<_>>().join(" ")
}

/// A decimal: "2.5" is "two point five", ".5" "point five", "1,234.56" "one thousand two hundred thirty four point five six".
fn decimal(text: &str) -> Option<String> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    if !valid_thousands(whole) && !whole.is_empty() {
        return None;
    }
    let whole = whole.replace(',', "");
    if !whole.chars().all(|c| c.is_ascii_digit()) || !part.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut said = if whole.is_empty() { String::new() } else { cardinal(whole.parse().ok()?) };
    if !part.is_empty() {
        if !said.is_empty() {
            said.push(' ');
        }
        said.push_str("point ");
        said.push_str(&digits(part));
    }
    Some(said)
}

/// The digits of a number and what follows them: "21st" is "21", "st".
fn split_suffix(text: &str) -> (&str, &str) {
    let end = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.'))).unwrap_or(text.len());
    (text[..end].trim_end_matches('.'), &text[end..])
}

/// A year: 1969 is "nineteen sixty nine", 2005 "two thousand five", 2026 "twenty twenty six", 1900 "nineteen hundred".
fn year(n: u64) -> String {
    match n {
        2000..=2009 => cardinal(n),
        1100..=2099 if n.is_multiple_of(100) => format!("{} hundred", cardinal(n / 100)),
        1100..=2099 => {
            let (high, low) = (n / 100, (n % 100) as usize);
            let low = if low < 10 { format!("oh {}", ONES[low]) } else { tens(low) };
            format!("{} {low}", cardinal(high))
        }
        _ => cardinal(n),
    }
}

/// A fraction: "1/2" is "one half", "3/4" "three quarters", "2/3" "two thirds", "24/7" "twenty four seven".
fn fraction(top: &str, bottom: &str) -> String {
    let (n, d): (u64, u64) = (top.parse().unwrap_or(0), bottom.parse().unwrap_or(0));
    if n >= d || d == 0 {
        return format!("{} {}", cardinal(n), cardinal(d));
    }
    let part = match (d, n == 1) {
        (2, true) => "half".to_string(),
        (2, false) => "halves".to_string(),
        (4, true) => "quarter".to_string(),
        (4, false) => "quarters".to_string(),
        (3 | 5..=10, true) => ordinal(&cardinal(d)),
        (3 | 5..=10, false) => plural(&ordinal(&cardinal(d))),
        _ => return format!("{} {}", cardinal(n), cardinal(d)),
    };
    format!("{} {part}", cardinal(n))
}

/// A whole number in words, as said in American English: 1234 is "one thousand two hundred thirty four".
pub fn cardinal(n: u64) -> String {
    if n < 20 {
        return ONES[n as usize].to_string();
    }
    let mut groups = Vec::new();
    let mut rest = n;
    while rest > 0 {
        groups.push((rest % 1000) as usize);
        rest /= 1000;
    }
    let mut words = Vec::new();
    for (scale, &group) in groups.iter().enumerate().rev() {
        if group > 0 {
            words.push(hundreds(group));
            if scale > 0 {
                words.push(SCALES[scale].to_string());
            }
        }
    }
    words.join(" ")
}

fn hundreds(n: usize) -> String {
    match (n / 100, n % 100) {
        (0, rest) => tens(rest),
        (high, 0) => format!("{} hundred", ONES[high]),
        (high, rest) => format!("{} hundred {}", ONES[high], tens(rest)),
    }
}

fn tens(n: usize) -> String {
    match n {
        0..=19 => ONES[n].to_string(),
        _ if n.is_multiple_of(10) => TENS[n / 10].to_string(),
        _ => format!("{} {}", TENS[n / 10], ONES[n % 10]),
    }
}

/// The ordinal of a number in words: "twenty one" is "twenty first", "twelve" "twelfth", "forty" "fortieth".
fn ordinal(words: &str) -> String {
    let (front, last) = words.rsplit_once(' ').map_or(("", words), |(front, last)| (front, last));
    let last = match last {
        "one" => "first".to_string(),
        "two" => "second".to_string(),
        "three" => "third".to_string(),
        "five" => "fifth".to_string(),
        "eight" => "eighth".to_string(),
        "nine" => "ninth".to_string(),
        "twelve" => "twelfth".to_string(),
        _ if last.ends_with('y') => format!("{}ieth", &last[..last.len() - 1]),
        _ => format!("{last}th"),
    };
    if front.is_empty() { last } else { format!("{front} {last}") }
}

/// Many of the last word: "nineteen ninety" is "nineteen nineties".
fn plural(words: &str) -> String {
    let (front, last) = words.rsplit_once(' ').map_or(("", words), |(front, last)| (front, last));
    let last = if let Some(stem) = last.strip_suffix('y') { format!("{stem}ies") } else { format!("{last}s") };
    if front.is_empty() { last } else { format!("{front} {last}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers() {
        assert_eq!(spoken("I have 3 cats and 42 fish."), "I have three cats and forty two fish.");
        assert_eq!(spoken("It has 1,000,000 stars"), "It has one million stars");
        assert_eq!(spoken("about 12,345 people"), "about twelve thousand three hundred forty five people");
        assert_eq!(spoken("0 and 100 and 115"), "zero and one hundred and one hundred fifteen");
        assert_eq!(spoken("it was -5 outside"), "it was minus five outside");
        assert_eq!(spoken("1, 2, 3."), "one, two, three.");
    }

    #[test]
    fn years_decades_and_ordinals() {
        assert_eq!(spoken("In 1969, and again in 2026."), "In nineteen sixty nine, and again in twenty twenty six.");
        assert_eq!(
            spoken("2005 and 1905 and 1900 and 2000"),
            "two thousand five and nineteen oh five and nineteen hundred and two thousand"
        );
        assert_eq!(spoken("the 1990s, the '80s"), "the nineteen nineties, the eighties");
        assert_eq!(spoken("the 1st, 2nd, 3rd, 12th, 21st and 40th"), "the first, second, third, twelfth, twenty first and fortieth");
    }

    #[test]
    fn decimals_and_percentages() {
        assert_eq!(spoken("It's 2.5 times bigger."), "It's two point five times bigger.");
        assert_eq!(spoken("pi is 3.14"), "pi is three point one four");
        assert_eq!(spoken("up 50% or 2.5%"), "up fifty percent or two point five percent");
        assert_eq!(spoken("version 2.0.3"), "version two point zero point three");
    }

    #[test]
    fn money() {
        assert_eq!(spoken("It costs $5."), "It costs five dollars.");
        assert_eq!(spoken("$1 or $5.50 or $0.99"), "one dollar or five dollars and fifty cents or ninety nine cents");
        assert_eq!(spoken("£20 and €3.05"), "twenty pounds and three euros and five cents");
        assert_eq!(spoken("₦500 or KSh 200"), "five hundred naira or two hundred shillings");
        assert_eq!(spoken("Ksh200"), "two hundred shillings");
        assert_eq!(spoken("a $1.5 million house"), "a one point five million dollars house");
        assert_eq!(spoken("$5k"), "five thousand dollars");
        assert_eq!(spoken("($1,200)"), "(one thousand two hundred dollars)");
    }

    #[test]
    fn times() {
        assert_eq!(spoken("at 3:30 today"), "at three thirty today");
        assert_eq!(spoken("by 10:05, or 9:00"), "by ten oh five, or nine o'clock");
        assert_eq!(spoken("at 3:30pm"), "at three thirty P M");
        assert_eq!(spoken("at 7 am."), "at seven A M.");
        assert_eq!(spoken("7am"), "seven A M");
        assert_eq!(spoken("the score was 3:1"), "the score was three one");
    }

    #[test]
    fn ranges_fractions_and_units() {
        assert_eq!(spoken("5-10 minutes"), "five to ten minutes");
        assert_eq!(spoken("half is 1/2, then 3/4 and 2/3"), "half is one half, then three quarters and two thirds");
        assert_eq!(spoken("open 24/7"), "open twenty four seven");
        assert_eq!(spoken("a 5km run, 1 kg of rice"), "a five kilometers run, one kilogram of rice");
        assert_eq!(spoken("It's 20°C."), "It's twenty degrees Celsius.");
    }

    #[test]
    fn letters_and_digits_together() {
        assert_eq!(spoken("Qwen3 and COVID-19"), "Qwen three and COVID nineteen");
        assert_eq!(spoken("a 4B model in 3D"), "a four B model in three D");
        assert_eq!(spoken("call 0712 345 678"), "call zero seven one two three hundred forty five six hundred seventy eight");
        assert_eq!(spoken("call 0712345678"), "call zero seven one two three four five six seven eight");
        assert_eq!(spoken("+254"), "plus two five four");
        assert_eq!(spoken("#1 fan"), "number one fan");
    }

    #[test]
    fn symbols_and_short_forms() {
        assert_eq!(spoken("salt & pepper, R&D"), "salt and pepper, R and D");
        assert_eq!(spoken("fruit, e.g. mangoes"), "fruit, for example mangoes");
        assert_eq!(spoken("the U.S. and the U.K."), "the U S and the U K.");
        assert_eq!(spoken("visit zuri.io or www.bbc.co.uk."), "visit zuri dot io or W W W dot bbc dot co dot uk.");
        assert_eq!(spoken("It's at ukoo.network."), "It's at ukoo dot network.");
        assert_eq!(spoken("Ukoo.network has the waitlist."), "Ukoo dot network has the waitlist.");
        assert_eq!(spoken("The network is down."), "The network is down.");
        assert_eq!(spoken("and/or"), "and or");
        assert_eq!(spoken("Hello, world!"), "Hello, world!");
    }

    #[test]
    fn short_forms_whose_dot_ends_nothing() {
        assert_eq!(spoken("Dr. Smith and Mr. Okafor live on Main St."), "Doctor Smith and Mister Okafor live on Main Street.");
        assert_eq!(spoken("St. Louis, then No. 5 on Moi Ave. today"), "Saint Louis, then number five on Moi Avenue today");
        assert_eq!(spoken("No. I won't."), "No. I won't.");
    }
}
