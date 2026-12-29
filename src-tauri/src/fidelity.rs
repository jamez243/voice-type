//! Checks that a model's cleanup kept what was said.
//!
//! Both texts are reduced to comparable words, so "twenty five" equals "25" and
//! "don't" equals "do not". Every word that then went missing or appeared needs
//! a reason, such as a filler or a spoken correction. Without one the caller
//! uses its rule-based text: a needless fallback is cheap, a changed message is
//! not.

pub type Reason = &'static str;

/// How far back a spoken correction may reach.
const CORRECTION_REACH: usize = 8;
const MAX_WORDS: usize = 1500;

const FILLERS: [&str; 9] = ["um", "umm", "uh", "uhh", "er", "erm", "ah", "hmm", "mm"];
/// Fillers only when punctuation sets them apart: "I like it" needs its "like".
const SOFT_FILLERS: [&[&str]; 11] = [
    &["you", "know"], &["i", "mean"], &["like"], &["so"], &["well"], &["okay"], &["yeah"],
    &["right"], &["actually"], &["basically"], &["anyway"],
];
/// Small talk that may go at the start of a sentence without punctuation.
const OPENERS: [&str; 5] = ["so", "well", "okay", "basically", "anyway"];
const STUTTERS: [&str; 15] = [
    "i", "the", "a", "an", "and", "but", "or", "of", "to", "we", "they", "he", "she", "my", "our",
];
const NEGATIONS: [&str; 10] = [
    "not", "no", "never", "none", "nothing", "nobody", "nowhere", "neither", "nor", "without",
];
/// Words a written list does without: its cues, "and", and articles.
const LIST_CUES: [&str; 9] = ["number", "step", "item", "bullet", "point", "next", "and", "a", "an"];
/// The longest come first.
const MARKERS: [&[&str]; 15] = [
    &["actually", "no"],
    &["no", "make", "that"], &["no", "wait"], &["wait", "no"], &["no", "sorry"], &["oh", "wait"],
    &["make", "that"], &["scratch", "that"], &["strike", "that"], &["or", "rather"],
    &["i", "mean"], &["sorry"], &["actually"], &["no"], &["wait"],
];
/// Spoken symbols. How they should be written is a guess, so models garble them.
const SPOKEN_SYMBOLS: [&str; 7] =
    ["dot", "slash", "backslash", "colon", "underscore", "hyphen", "semicolon"];

#[derive(Debug, Clone, PartialEq)]
struct Word {
    text: String,
    /// Punctuation follows.
    closed: bool,
    /// First word of a sentence or line.
    first: bool,
}

/// True for spoken addresses and paths, such as "ten dot three" or "slash home".
pub fn has_spoken_symbols(spoken: &str) -> bool {
    let found = spoken
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| SPOKEN_SYMBOLS.contains(&word.to_lowercase().as_str()));
    found || spoken.to_lowercase().contains("at sign")
}

/// Ok when `cleaned` says what `spoken` said.
pub fn check(spoken: &str, cleaned: &str) -> Result<(), Reason> {
    let mut said = words(spoken);
    let wrote = words(cleaned);
    accept_clock_times(&mut said, cleaned);
    if said.len() > MAX_WORDS || wrote.len() > MAX_WORDS {
        return Err("too long to check");
    }
    let (mut kept, matched) = align(&said, &wrote);
    let mut excused = vec![false; said.len()];
    let mut added: Vec<usize> = (0..wrote.len()).filter(|index| !matched[*index]).collect();

    for (start, end) in corrections(&said, &kept) {
        excused[start..end].fill(true);
        let from = start.saturating_sub(CORRECTION_REACH);
        for index in from..start {
            if !kept[index] && !NEGATIONS.contains(&said[index].text.as_str()) {
                excused[index] = true;
            }
        }
        // "Four bags, or rather five" becomes "five bags": the word moved.
        for index in end..(end + CORRECTION_REACH).min(said.len()) {
            if kept[index] {
                continue;
            }
            if let Some(at) = added.iter().position(|add| wrote[*add].text == said[index].text) {
                added.remove(at);
                kept[index] = true;
            }
        }
    }

    let list = is_list(cleaned);
    for index in 0..said.len() {
        if kept[index] || excused[index] || may_drop(&said, index, list) {
            continue;
        }
        return Err(kind(&said[index].text, "lost a negation", "changed a number", "lost words"));
    }
    for index in added {
        let text = wrote[index].text.as_str();
        if text != "and" {
            return Err(kind(text, "added a negation", "changed a number", "added words"));
        }
    }
    Ok(())
}

/// Parakeet writes the time 6:45 as "6.45". S1-mini tells it from a decimal by
/// the sentence, so "6.45" may come back as "6:45", and as no other number.
fn accept_clock_times(said: &mut [Word], cleaned: &str) {
    let written: Vec<&str> = cleaned
        .split(|ch: char| !(ch.is_ascii_digit() || ch == ':'))
        .map(|token| token.trim_matches(':'))
        .collect();
    for word in said {
        let Some((hour, minute)) = word.text.strip_prefix('#').and_then(|number| number.split_once('.')) else {
            continue;
        };
        let below = |text: &str, limit: u8| text.parse::<u8>().is_ok_and(|value| value < limit);
        let clock = format!("{hour}:{minute}");
        if minute.len() == 2 && below(hour, 24) && below(minute, 60) && written.contains(&clock.as_str()) {
            if let Some(same) = words(&clock).pop() {
                word.text = same.text;
            }
        }
    }
}

fn kind(word: &str, negation: Reason, number: Reason, other: Reason) -> Reason {
    if NEGATIONS.contains(&word) {
        negation
    } else if word.starts_with('#') {
        number
    } else {
        other
    }
}

/// Correction markers that the model removed along with something before them.
fn corrections(said: &[Word], kept: &[bool]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut index = 1;
    while index < said.len() {
        let length = MARKERS.iter().find_map(|marker| {
            let here = says(said, index, marker);
            // A lone "no" or "wait" is a marker only between pauses.
            let lone = matches!(*marker, ["no"] | ["wait"]);
            let paused = said[index - 1].closed && said[index].closed;
            (here && (!lone || paused)).then_some(marker.len())
        });
        let Some(length) = length else {
            index += 1;
            continue;
        };
        let end = index + length;
        let removed = kept[index..end].iter().all(|kept| !kept);
        let from = index.saturating_sub(CORRECTION_REACH);
        let replaced = (from..index)
            .filter(|at| !kept[*at] && !FILLERS.contains(&said[*at].text.as_str()) && !["and", "or"].contains(&said[*at].text.as_str()))
            .count();
        // The new wording must be as long as the old: "order twelve, no make
        // that fifteen, chairs" replaces "twelve", not "order twelve".
        let wording = said[end..].iter().position(|word| word.closed);
        let wording = wording.map_or(said.len() - end, |last| last + 1);
        if removed && (1..=wording).contains(&replaced) {
            found.push((index, end));
        }
        index = end;
    }
    found
}

fn says(said: &[Word], index: usize, phrase: &[&str]) -> bool {
    said.get(index..index + phrase.len())
        .is_some_and(|words| words.iter().zip(phrase).all(|(word, part)| word.text == *part))
}

fn may_drop(said: &[Word], index: usize, list: bool) -> bool {
    let word = said[index].text.as_str();
    if FILLERS.contains(&word) || (list && LIST_CUES.contains(&word)) {
        return true;
    }
    if said[index].first && OPENERS.contains(&word) {
        return true;
    }
    let set_apart = SOFT_FILLERS.iter().any(|phrase| {
        (0..phrase.len()).any(|offset| {
            let Some(start) = index.checked_sub(offset) else {
                return false;
            };
            let last = start + phrase.len() - 1;
            says(said, start, phrase)
                && (said[start].first || said[start - 1].closed)
                && (said[last].closed || last + 1 == said.len())
        })
    });
    set_apart || is_stutter(said, index)
}

/// "The, uh, the store" and "I was I was going". Not "very very" or "had had".
fn is_stutter(said: &[Word], index: usize) -> bool {
    let next = said[index + 1..]
        .iter()
        .find(|word| !FILLERS.contains(&word.text.as_str()));
    if STUTTERS.contains(&said[index].text.as_str())
        && next.is_some_and(|next| next.text == said[index].text)
    {
        return true;
    }
    (2..=4).any(|length| {
        (0..length).any(|offset| {
            let Some(start) = index.checked_sub(offset) else {
                return false;
            };
            let same = |at: usize| said.get(start + at).map(|word| &word.text);
            (0..length).all(|at| same(at).is_some() && same(at) == same(at + length))
        })
    })
}

fn is_list(text: &str) -> bool {
    let item = |line: &&str| {
        let line = line.trim_start();
        line.starts_with("- ")
            || line
                .split_once(". ")
                .is_some_and(|(number, _)| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    };
    text.lines().filter(item).count() >= 2
}

/// Longest common word sequence. Ties keep the later spoken word, because a
/// correction replaces what came before it.
fn align(said: &[Word], wrote: &[Word]) -> (Vec<bool>, Vec<bool>) {
    let width = wrote.len() + 1;
    let mut best = vec![0u16; (said.len() + 1) * width];
    for i in 1..=said.len() {
        for j in 1..=wrote.len() {
            best[i * width + j] = if said[i - 1].text == wrote[j - 1].text {
                best[(i - 1) * width + j - 1] + 1
            } else {
                best[(i - 1) * width + j].max(best[i * width + j - 1])
            };
        }
    }
    let (mut kept, mut matched) = (vec![false; said.len()], vec![false; wrote.len()]);
    let (mut i, mut j) = (said.len(), wrote.len());
    while i > 0 && j > 0 {
        if said[i - 1].text == wrote[j - 1].text {
            kept[i - 1] = true;
            matched[j - 1] = true;
            i -= 1;
            j -= 1;
        } else if best[(i - 1) * width + j] >= best[i * width + j - 1] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    (kept, matched)
}

fn words(text: &str) -> Vec<Word> {
    let text = text.replace(['\u{2019}', '\u{2018}'], "'");
    let mut plain: Vec<Word> = Vec::new();
    for line in text.lines() {
        let mut first = true;
        for raw in line.split_whitespace() {
            let parts = split_word(raw);
            let count = parts.len();
            let closed = raw.ends_with([',', '.', '!', '?', ';', ':', '\u{2014}']);
            let ended = raw.ends_with(['.', '!', '?', ':']) && !matches!(raw, "a.m." | "p.m.");
            for (at, part) in parts.into_iter().enumerate() {
                plain.push(Word {
                    text: part,
                    closed: closed && at + 1 == count,
                    first: first && at == 0,
                });
            }
            if count > 0 {
                first = ended;
            }
        }
    }
    join_numbers(plain)
}

fn split_word(raw: &str) -> Vec<String> {
    let dollars = raw.trim_start_matches(['"', '\'', '(', '*']).starts_with('$');
    let percent = raw.trim_end_matches(['.', ',', '!', '?', ')', '"']).ends_with('%');
    if raw == "&" {
        return vec!["and".into()];
    }
    let core = raw.trim_matches(|ch: char| !ch.is_alphanumeric());
    if core.is_empty() {
        return Vec::new();
    }
    let lower = core.to_lowercase();
    if matches!(lower.as_str(), "a.m" | "p.m") {
        return vec![lower.replace('.', "")];
    }
    if core.starts_with(|ch: char| ch.is_ascii_digit()) && !core.contains(['/', '\\', '@', '_', '-']) {
        let end = core
            .find(|ch: char| !(ch.is_ascii_digit() || ".,:".contains(ch)))
            .unwrap_or(core.len());
        let number = core[..end].replace(',', "");
        let number = number.trim_end_matches(":00").replace(':', "");
        let mut parts = vec![format!("#{number}")];
        let unit = &lower[end..];
        if !matches!(unit, "" | "st" | "nd" | "rd" | "th") {
            parts.push(unit.replace('.', ""));
        }
        if dollars {
            parts.push("dollars".into());
        }
        if percent {
            parts.push("percent".into());
        }
        return parts;
    }
    // Paths, addresses, and code must come back letter for letter.
    if core.contains(['/', '\\', '@', '_', '.', ':']) {
        return vec![core.to_string()];
    }
    if core.contains(['-', '\u{2014}', '\u{2013}']) {
        return core
            .split(['-', '\u{2014}', '\u{2013}'])
            .flat_map(split_word)
            .collect();
    }
    let two = |first: &str, second: &str| vec![first.to_string(), second.to_string()];
    match lower.as_str() {
        "can't" | "cant" | "cannot" => return two("can", "not"),
        "won't" | "wont" => return two("will", "not"),
        "dont" | "didnt" | "doesnt" | "isnt" | "wasnt" | "arent" | "werent" | "havent" | "hasnt"
        | "hadnt" | "wouldnt" | "couldnt" | "shouldnt" => {
            return two(&lower[..lower.len() - 2], "not");
        }
        "gonna" => return two("going", "to"),
        "wanna" => return two("want", "to"),
        "gotta" => return two("got", "to"),
        "kinda" => return two("kind", "of"),
        "sorta" => return two("sort", "of"),
        "cuz" | "'cause" => return vec!["because".into()],
        "ok" => return vec!["okay".into()],
        "dollar" => return vec!["dollars".into()],
        _ => {}
    }
    if let Some(verb) = lower.strip_suffix("n't") {
        return two(verb, "not");
    }
    vec![lower.replace('\'', "")]
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Below ten, including digits already written that way.
    Unit(u64),
    Teen(u64),
    Tens(u64),
    Scale(u64),
    /// A number the text already wrote in digits.
    Whole(u64),
}

const UNITS: [&str; 10] =
    ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
const ORDINAL_UNITS: [&str; 9] =
    ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth"];
const TEENS: [&str; 10] = [
    "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen",
    "eighteen", "nineteen",
];
const TENS: [&str; 8] =
    ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

fn number_part(word: &str) -> Option<Part> {
    let at = |list: &[&str], word: &str| list.iter().position(|item| *item == word).map(|at| at as u64);
    if let Some(digits) = word.strip_prefix('#') {
        return digits.parse().ok().filter(|_| !digits.contains('.')).map(Part::Whole);
    }
    if let Some(unit) = at(&UNITS, word).or_else(|| at(&ORDINAL_UNITS, word).map(|at| at + 1)) {
        return Some(Part::Unit(unit));
    }
    let teen = if word == "twelfth" { "twelve" } else { word.strip_suffix("th").unwrap_or(word) };
    if let Some(teen) = at(&TEENS, teen) {
        return Some(Part::Teen(teen + 10));
    }
    let tens = word.strip_suffix("ieth").map(|stem| format!("{stem}y"));
    if let Some(tens) = at(&TENS, tens.as_deref().unwrap_or(word)) {
        return Some(Part::Tens((tens + 2) * 10));
    }
    match word {
        "hundred" => Some(Part::Scale(100)),
        "thousand" => Some(Part::Scale(1000)),
        "million" => Some(Part::Scale(1_000_000)),
        _ => None,
    }
}

/// Turns each run of number words into one "#" word: "two hundred" and "200"
/// both give "#200", "five thirty" and "5:30" both give "#530".
fn join_numbers(plain: Vec<Word>) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::with_capacity(plain.len());
    let mut index = 0;
    while index < plain.len() {
        let part = |at: usize| plain.get(at).and_then(|word| number_part(&word.text));
        let a_hundred = plain[index].text == "a" && matches!(part(index + 1), Some(Part::Scale(_)));
        if part(index).is_none() && !a_hundred {
            out.push(plain[index].clone());
            index += 1;
            continue;
        }
        let begin = index;
        let mut digits = String::new();
        let (mut total, mut group) = (0u64, 0u64);
        let mut last: Option<Part> = None;
        if a_hundred {
            group = 1;
            last = Some(Part::Unit(1));
            index += 1;
        }
        loop {
            let Some(now) = part(index) else {
                break;
            };
            let joins = match (last, now) {
                (None, _) => true,
                (Some(_), Part::Scale(_)) => true,
                (Some(Part::Tens(_)), Part::Unit(unit)) => unit > 0,
                (Some(Part::Scale(_)), Part::Unit(_) | Part::Teen(_) | Part::Tens(_)) => true,
                _ => false,
            };
            if !joins {
                digits.push_str(&(total + group).to_string());
                (total, group) = (0, 0);
            }
            match now {
                Part::Unit(value) | Part::Teen(value) | Part::Tens(value) | Part::Whole(value) => {
                    group = group.saturating_add(value);
                }
                Part::Scale(100) => group = group.max(1).saturating_mul(100),
                Part::Scale(scale) => {
                    total = total.saturating_add(group.max(1).saturating_mul(scale));
                    group = 0;
                }
            }
            last = Some(now);
            index += 1;
            if plain[index - 1].closed {
                break;
            }
            let word = plain.get(index).map(|word| word.text.as_str());
            let follows = part(index + 1).is_some();
            // "Two hundred and five", "five oh five", "one point five".
            if word == Some("and") && matches!(now, Part::Scale(_)) && follows {
                index += 1;
            } else if matches!(word, Some("oh" | "o")) && follows {
                digits.push_str(&(total + group).to_string());
                (total, group) = (0, 0);
                last = Some(Part::Unit(0));
                index += 1;
            } else if word == Some("point") && follows {
                digits.push_str(&(total + group).to_string());
                digits.push('.');
                (total, group) = (0, 0);
                last = None;
                index += 1;
            }
        }
        digits.push_str(&(total + group).to_string());
        out.push(Word {
            text: format!("#{digits}"),
            closed: plain[index - 1].closed,
            first: plain[begin].first,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_forms_compare_equal() {
        let same = [
            ("twenty five units at three dollars", "25 units at $3"),
            ("two hundred and five people", "205 people"),
            ("two thousand three hundred", "2,300"),
            ("a hundred percent", "100%"),
            ("at five thirty pm", "at 5:30 PM"),
            ("at five p.m.", "at 5:00 p.m."),
            ("at five oh five", "at 5:05"),
            ("twenty twenty six", "2026"),
            ("version one point five", "version 1.5"),
            ("March ninth", "March 9th"),
            ("the twenty first", "the 21st"),
            ("I don't, I can't", "I do not, I cannot"),
            ("it's gonna rain", "It's going to rain."),
        ];
        for (left, right) in same {
            let text = |text| words(text).into_iter().map(|word| word.text).collect::<Vec<_>>();
            assert_eq!(text(left), text(right), "{left}");
        }
    }

    #[test]
    fn good_cleanups_pass() {
        let samples = [
            ("um so I think we should uh meet on tuesday no wait wednesday at five", "So I think we should meet on Wednesday at 5."),
            ("send it to bob I mean rob before noon", "Send it to Rob before noon."),
            ("Call the plumber, actually no, call the electrician.", "Call the electrician."),
            ("We need paint, tape and a drop cloth.", "We need:\n- Paint\n- Tape\n- Drop cloth"),
            ("Order twelve, no make that fifteen, chairs.", "Order 15 chairs."),
            ("Get ice, and charge it. Dave has chairs, no wait, tables.", "- Get ice\n- Charge it\n\nDave has tables."),
            ("Turn left at the light, sorry, turn right at the light.", "Turn right at the light."),
            ("Tell Karen, wait no, tell Melissa that lunch is moved.", "Tell Melissa that lunch is moved."),
            ("We need four bags of soil, or rather five.", "We need five bags of soil."),
            ("I was, like, going to the, uh, the store.", "I was going to the store."),
            ("first buy milk second call mom third pay the rent", "1. Buy milk.\n2. Call mom.\n3. Pay the rent."),
            ("Number one, check the logs. Number two, restart it.", "1. Check the logs.\n2. Restart it."),
            ("I need milk eggs bread and some coffee", "I need:\n- Milk\n- Eggs\n- Bread\n- Some coffee"),
            ("yeah no I don't think that's gonna work, you know", "Yeah, no, I don't think that's going to work."),
            ("Copy it to C:\\Work\\Projects.", "Copy it to C:\\Work\\Projects."),
        ];
        for (spoken, cleaned) in samples {
            assert_eq!(check(spoken, cleaned), Ok(()), "{spoken}");
        }
    }

    #[test]
    fn changed_meaning_is_caught() {
        let samples = [
            ("can you tell me what the capital of france is", "The capital of France is Paris."),
            ("Translate good morning into Spanish.", "Good morning."),
            ("Don't restart the router until I tell you.", "Restart the router until I tell you."),
            ("No, don't wait for me, just go ahead.", "Just go ahead."),
            ("Delete the file, no wait, don't delete it.", "Delete the file."),
            ("Delete the file, no wait, don't delete it.", "Delete the file. Don't delete it."),
            ("Don't send it to Bob, I mean Rob.", "Send it to Rob."),
            ("Meet Tuesday, no wait, Wednesday.", "Meet Tuesday."),
            ("Order twelve, no make that fifteen, chairs.", "15 chairs."),
            ("The code is 5512.", "The code is 5521."),
            ("Set it to one point five.", "Set it to 15."),
            ("I sort of like the blue tile better", "I sort of the blue tile better"),
            ("I actually like it", "I like it"),
            ("I had had enough", "I had enough"),
            ("It might be the cable but it could also be the port.", "It might be the cable."),
            ("Copy it to C:\\Work\\Projects.", "Copy it to C:\\Work\\Project."),
            ("Give me five names for a cat.", "1. Momo\n2. Luna\n3. Luna"),
            ("He said it works.", "He never said it works."),
        ];
        for (spoken, cleaned) in samples {
            assert!(check(spoken, cleaned).is_err(), "{spoken} -> {cleaned}");
        }
    }

    #[test]
    fn a_time_written_with_a_point_may_become_a_clock_time() {
        let same = [
            ("Wake me up at 6.45.", "Wake me up at 6:45."),
            ("Dinner is at 7.30 pm on Friday.", "Dinner is at 7:30pm on Friday."),
            ("It leaves at 10.05 and gets in at 1120.", "It leaves at 10:05 and gets in at 11:20."),
            ("Lunch is at 12.00.", "Lunch is at 12:00."),
            ("Set it to 6.45.", "Set it to 6.45."),
        ];
        for (spoken, cleaned) in same {
            assert_eq!(check(spoken, cleaned), Ok(()), "{spoken}");
        }
        let changed = [
            ("Wake me up at 6.45.", "Wake me up at 6:54."),
            ("Wake me up at 6.45.", "Wake me up at 16:45."),
            ("Set it to 6.45.", "Set it to 645."),
            ("Set it to 6.75.", "Set it to 6:75."),
            ("Set it to 6.5.", "Set it to 6:50."),
            ("Set it to 99.30.", "Set it to 99:30."),
            ("Wake me up at 6:45.", "Wake me up at 6.45."),
        ];
        for (spoken, cleaned) in changed {
            assert_eq!(check(spoken, cleaned), Err("changed a number"), "{spoken} -> {cleaned}");
        }
    }

    #[test]
    fn plain_speech_may_gain_punctuation_and_capitals() {
        let samples = [
            ("I called the plumber he said he can come on Thursday but not before noon is that okay", "I called the plumber. He said he can come on Thursday, but not before noon. Is that okay?"),
            ("Um so I think we should uh meet on Tuesday no wait Wednesday at 5.", "So I think we should meet on Wednesday at 5."),
            ("Shopping list milk next item eggs next item bread.", "Shopping list:\n- Milk\n- Eggs\n- Bread"),
            ("No I don't want the blue one I want the green one.", "No, I don't want the blue one. I want the green one."),
        ];
        for (spoken, cleaned) in samples {
            assert_eq!(check(spoken, cleaned), Ok(()), "{spoken}");
        }
    }

    #[test]
    fn spoken_symbols_are_noticed() {
        assert!(has_spoken_symbols("the server is at ten dot three dot three"));
        assert!(has_spoken_symbols("open slash home"));
        assert!(!has_spoken_symbols("The dots are blue at 192.0.2.6."));
    }
}
