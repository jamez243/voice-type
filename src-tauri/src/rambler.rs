//! Rambler natural-speech cleanup: fillers, stutters, self-corrections, and
//! sentence punctuation.
//!
//! Words are cut only when the speech clearly calls for it. A leftover "um" or
//! correction is a smaller fault than a lost word, so unsure cases stay as
//! spoken. Corrections run until stable, so "5, actually 6, no wait 7"
//! collapses fully.

use fancy_regex::Regex;
use std::sync::LazyLock;

static FILLER: LazyLock<Regex> = LazyLock::new(|| {
    // All capitals is an abbreviation, such as "the ER".
    Regex::new(r"(?:^|\s)(?:[Uu]+m+|[Uu]+h+|[Aa]+h+|[Ee]+r+m*|[Hh]+m+)(?=\s|,|\.|$)")
        .expect("filler regex")
});

static QUESTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:what|where|when|why|who|whom|whose|which|how|is|are|am|was|were|do|does|did|can|could|will|would|shall|should|have|has|had)\b",
    )
    .expect("question regex")
});

static MULTI_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}").expect("space regex"));

static SPACE_BEFORE_PUNCT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+([,\.!\?]+)(?=\s|$)").expect("punct regex"));

static REPEATED_COMMA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r",(?:\s*,)+").expect("comma regex"));

/// Words nobody doubles on purpose. "That that", "had had", "very very", and
/// "told you you" are all good English, so they are not here.
const STUTTERS: [&str; 15] = [
    "i", "the", "a", "an", "and", "but", "or", "of", "to", "we", "they", "he", "she", "my", "our",
];

/// These only ever announce a correction. The longest come first.
const STRONG_MARKERS: [&[&str]; 7] = [
    &["no", "make", "that"],
    &["no", "wait"],
    &["wait", "no"],
    &["oh", "wait"],
    &["make", "that"],
    &["scratch", "that"],
    &["or", "rather"],
];
/// These are also everyday words, so they need more proof.
const WEAK_MARKERS: [&[&str]; 3] = [&["i", "mean"], &["actually"], &["sorry"]];

const NUMBERS: [&str; 28] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
    "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const UNITS: [&str; 17] = [
    "am", "pm", "a.m", "p.m", "o'clock", "percent", "dollars", "hundred", "thousand", "million",
    "minutes", "hours", "days", "weeks", "months", "years", "people",
];
const DAYS: [&str; 11] = [
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "today",
    "tomorrow", "tonight", "yesterday",
];
const MONTHS: [&str; 12] = [
    "january", "february", "march", "april", "may", "june", "july", "august", "september",
    "october", "november", "december",
];
const COLORS: [&str; 12] = [
    "red", "blue", "green", "yellow", "orange", "purple", "pink", "black", "white", "gray",
    "grey", "brown",
];
const PREPOSITIONS: [&str; 10] = [
    "at", "on", "in", "by", "to", "from", "for", "with", "before", "after",
];
/// "This one" and "no one" are not amounts.
const BEFORE_PRONOUN_ONE: [&str; 9] = [
    "this", "that", "no", "any", "every", "which", "the", "each", "some",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    Day,
    Month,
    Color,
    Name,
}

pub fn clean(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }

    let mut text = raw.trim().to_string();
    text = replace_all(&FILLER, &text, " ");
    for _ in 0..8 {
        let mut next = resolve_corrections(&text);
        next = dedupe_stutter(&next);
        next = replace_all(&MULTI_SPACE, &next, " ");
        if next == text {
            break;
        }
        text = next;
    }

    text = text.trim().to_string();
    text = replace_all(&SPACE_BEFORE_PUNCT, &text, "$1");
    text = replace_all(&REPEATED_COMMA, &text, ",");
    // "Um, hello" leaves its comma behind.
    text = text.trim_start_matches([',', '.', ' ']).to_string();
    while text.ends_with(',') {
        text.pop();
        let trimmed = text.trim_end().to_string();
        text = trimmed;
    }
    if text.is_empty() {
        return String::new();
    }

    text = capitalize_sentences(&text);
    if !ends_with_terminal(&text) {
        if QUESTION.is_match(&text).unwrap_or(false) {
            text.push('?');
        } else {
            text.push('.');
        }
    }
    text
}

struct Token<'a> {
    start: usize,
    raw: &'a str,
    /// The word without the punctuation around it.
    core: &'a str,
    lower: String,
}

impl Token<'_> {
    fn ends_sentence(&self) -> bool {
        self.raw.ends_with(['.', '!', '?']) && !UNITS.contains(&self.lower.as_str())
    }

    fn ends_clause(&self) -> bool {
        self.raw.ends_with([',', ';', ':', '.', '!', '?'])
    }
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    text.split_whitespace()
        .map(|raw| {
            let core = raw.trim_matches(|ch: char| !ch.is_alphanumeric());
            Token {
                // `raw` is a slice of `text`, so the difference is its offset.
                start: raw.as_ptr() as usize - text.as_ptr() as usize,
                raw,
                core,
                lower: core.to_lowercase(),
            }
        })
        .collect()
}

/// Applies the first clear correction, such as "at 5, actually 6". Both sides
/// must be the same kind of thing. "I actually like it" is left alone.
fn resolve_corrections(text: &str) -> String {
    let words = tokens(text);
    for index in 1..words.len() {
        let found = |markers: &[&[&str]]| {
            markers.iter().find_map(|marker| {
                let said = words.get(index..index + marker.len())?;
                said.iter().zip(*marker).all(|(word, part)| word.lower == *part).then_some(marker.len())
            })
        };
        let (length, strong) = match (found(&STRONG_MARKERS), found(&WEAK_MARKERS)) {
            (Some(length), _) => (length, true),
            (None, Some(length)) => (length, false),
            (None, None) => continue,
        };
        if let Some((from, to)) = correction(&words, index, index + length, strong) {
            return format!("{}{}", &text[..from], &text[to..]);
        }
    }
    text.to_string()
}

/// The byte range to cut when the words before `marker` are replaced by those
/// from `after` on.
fn correction(
    words: &[Token<'_>],
    marker: usize,
    after: usize,
    strong: bool,
) -> Option<(usize, usize)> {
    if words[marker - 1].ends_sentence() && !strong {
        return None;
    }
    // "5 pm, actually 6 pm": the unit belongs to the number.
    let unit = UNITS.contains(&words[marker - 1].lower.as_str());
    let old = (marker - 1).checked_sub(usize::from(unit))?;
    let kind = kind_of(words, old)?;
    let before = old.checked_sub(1).map(|index| &words[index]);
    // "Twenty five, actually thirty": the number starts earlier than this word.
    if kind == Kind::Number && old > 0 && kind_of(words, old - 1) == Some(Kind::Number) {
        return None;
    }
    // "On Monday, no wait, on Tuesday."
    let repeats_preposition = before.is_some_and(|word| {
        PREPOSITIONS.contains(&word.lower.as_str())
            && words.get(after).is_some_and(|next| next.lower == word.lower)
    });
    let new = after + usize::from(repeats_preposition);
    if kind_of(words, new)? != kind || words[new].lower == words[old].lower {
        return None;
    }
    if unit && words.get(new + 1).map(|word| &word.lower) != Some(&words[marker - 1].lower) {
        return None;
    }
    let last = new + usize::from(unit);
    // "Monday, sorry Tuesday is full" is two statements, not a correction.
    let stands_alone = words[last].ends_clause()
        || words
            .get(last + 1)
            .is_none_or(|next| PREPOSITIONS.contains(&next.lower.as_str()));
    let clear = match kind {
        // "Thanks Bob, sorry Ann" and "Bob, actually Ann" may both be meant.
        Kind::Name => {
            stands_alone
                && !words[marker - 1].ends_sentence()
                && (strong || words[marker].lower == "i")
        }
        _ => strong || stands_alone,
    };
    clear.then(|| (words[old].start, words[new].start))
}

fn kind_of(words: &[Token<'_>], index: usize) -> Option<Kind> {
    let word = words.get(index)?;
    let lower = word.lower.as_str();
    let capital = word.core.chars().next().is_some_and(char::is_uppercase);
    let before = index.checked_sub(1).map(|index| &words[index]);
    if NUMBERS.contains(&lower) {
        let pronoun = lower == "one"
            && before.is_some_and(|word| BEFORE_PRONOUN_ONE.contains(&word.lower.as_str()));
        return (!pronoun).then_some(Kind::Number);
    }
    if lower.starts_with(|ch: char| ch.is_ascii_digit()) {
        let rest = lower.trim_start_matches(|ch: char| ch.is_ascii_digit() || ":.,".contains(ch));
        return matches!(rest, "" | "am" | "pm" | "st" | "nd" | "rd" | "th" | "k")
            .then_some(Kind::Number);
    }
    if DAYS.contains(&lower) {
        return Some(Kind::Day);
    }
    if MONTHS.contains(&lower) {
        // "May" and "march" are also verbs.
        return (capital || !matches!(lower, "may" | "march")).then_some(Kind::Month);
    }
    if COLORS.contains(&lower) {
        return Some(Kind::Color);
    }
    let mid_sentence = before.is_some_and(|word| !word.ends_sentence());
    let pronoun = lower == "i" || lower.starts_with("i'") || lower.starts_with("i\u{2019}");
    (capital && mid_sentence && !pronoun).then_some(Kind::Name)
}

fn dedupe_stutter(text: &str) -> String {
    let mut result = String::new();
    let mut index = 0;
    while index < text.len() {
        if let Some(end) = word_end(text, index) {
            let word = &text[index..end];
            let mut consumed = end;
            let mut cursor = end;
            while let Some(after_space) = skip_whitespace(text, cursor) {
                let Some(next_end) = word_end(text, after_space) else {
                    break;
                };
                if !is_stutter(word, &text[after_space..next_end]) {
                    break;
                }
                consumed = next_end;
                cursor = next_end;
            }
            result.push_str(word);
            index = consumed;
            continue;
        }
        let ch = text[index..].chars().next().unwrap_or(' ');
        result.push(ch);
        index += ch.len_utf8();
    }
    result
}

fn word_end(text: &str, index: usize) -> Option<usize> {
    let mut chars = text[index..].chars();
    let first = chars.next()?;
    if !is_word_char(first) {
        return None;
    }
    let mut end = index + first.len_utf8();
    for ch in chars {
        if !is_word_char(ch) {
            break;
        }
        end += ch.len_utf8();
    }
    Some(end)
}

fn skip_whitespace(text: &str, index: usize) -> Option<usize> {
    let mut end = index;
    let mut saw = false;
    for ch in text[index..].chars() {
        if !ch.is_whitespace() {
            break;
        }
        saw = true;
        end += ch.len_utf8();
    }
    if saw { Some(end) } else { None }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_stutter(left: &str, right: &str) -> bool {
    let (first, second) = (left.to_lowercase(), right.to_lowercase());
    // "Vitamin A a day" and "in or OR" hold two different words.
    let abbreviation = |word: &str| word.len() > 1 && word.chars().all(char::is_uppercase);
    first == second
        && STUTTERS.contains(&first.as_str())
        && (first != "a" || left == right)
        && abbreviation(left) == abbreviation(right)
}

fn replace_all(regex: &Regex, text: &str, replacement: &str) -> String {
    regex.replace_all(text, replacement).into_owned()
}

pub fn apply(enabled: bool, raw: &str) -> String {
    if enabled {
        clean(raw)
    } else {
        raw.trim().to_string()
    }
}

fn capitalize_sentences(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut capitalize_next = true;
    // The current word, to tell "p.m." and "example.com" from a sentence end.
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            let inner_dot = word.trim_end_matches('.').contains('.');
            if word.ends_with(['.', '!', '?', '\u{0964}', '\u{3002}']) && !inner_dot {
                capitalize_next = true;
            }
            word.clear();
        } else {
            word.push(ch);
        }
        if capitalize_next && ch.is_alphabetic() {
            out.push(ch.to_uppercase().next().unwrap_or(ch));
            capitalize_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn ends_with_terminal(text: &str) -> bool {
    matches!(
        text.chars().last(),
        Some('.' | '!' | '?' | '\u{0964}' | '\u{3002}' | '\u{FF01}' | '\u{FF1F}')
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_whitespace() {
        assert_eq!(clean(""), "");
        assert_eq!(clean("   \n\t "), "");
        assert_eq!(clean("um uh ah"), "");
    }

    #[test]
    fn strips_fillers_and_capitalizes() {
        assert_eq!(clean("um hello"), "Hello.");
        assert_eq!(clean("uuum the thing"), "The thing.");
        assert_eq!(clean("uhhh okay"), "Okay.");
        assert_eq!(clean("ahhh sure"), "Sure.");
        assert_eq!(clean("erm wait"), "Wait.");
        assert_eq!(clean("hmm okay"), "Okay.");
        assert_eq!(clean("  er  hello  "), "Hello.");
    }

    #[test]
    fn fillers_do_not_eat_real_words() {
        assert_eq!(clean("the number"), "The number.");
        assert_eq!(clean("hum along"), "Hum along.");
        assert_eq!(clean("umbrella"), "Umbrella.");
        assert_eq!(clean("the ums are noted"), "The ums are noted.");
    }

    #[test]
    fn filler_before_comma_keeps_the_clause() {
        assert_eq!(clean("I said um, hello"), "I said, hello.");
    }

    #[test]
    fn dedupes_stutters_including_triples() {
        assert_eq!(clean("I I want the the cat"), "I want the cat.");
        assert_eq!(clean("I I I want"), "I want.");
        assert_eq!(clean("The the plan"), "The plan.");
        assert_eq!(clean("the\nthe plan"), "The plan.");
        assert_eq!(clean("I I'm ready"), "I'm ready.");
    }

    #[test]
    fn resolves_self_corrections() {
        assert_eq!(clean("at 5, actually 6"), "At 6.");
        assert_eq!(clean("Tuesday, no wait Wednesday"), "Wednesday.");
        assert_eq!(clean("see you at 5 actually 6"), "See you at 6.");
        assert_eq!(clean("blue, make that green"), "Green.");
        assert_eq!(clean("Monday oh wait Tuesday"), "Tuesday.");
        assert_eq!(clean("at 5, actually 6, no wait 7"), "At 7.");
    }

    #[test]
    fn corrects_only_like_with_like() {
        let samples = [
            ("See you Monday, I mean Tuesday.", "See you Tuesday."),
            ("Let's meet at 5 p.m., actually 6 p.m.", "Let's meet at 6 p.m."),
            ("Call me at 5:30, sorry, 6:30.", "Call me at 6:30."),
            ("On Monday, no wait, on Tuesday, we ship.", "On Tuesday, we ship."),
            ("Send it to Bob, I mean Rob, before noon.", "Send it to Rob, before noon."),
            ("See you at 5. No, wait, 6.", "See you at 6."),
            ("I need three, no wait, twenty five copies.", "I need twenty five copies."),
            ("The launch is in June, or rather July.", "The launch is in July."),
            ("Paint it red, scratch that, blue.", "Paint it blue."),
            ("Two hundred, no make that three hundred.", "Three hundred."),
            ("We should meet Tuesday, no wait Wednesday at five.", "We should meet Wednesday at five."),
        ];
        for (spoken, expected) in samples {
            assert_eq!(clean(spoken), expected, "{spoken}");
        }
    }

    #[test]
    fn unsure_corrections_keep_every_word() {
        let samples = [
            "Delete the file, no wait, don't delete it.",
            "Buy milk. Scratch that. Buy eggs.",
            "Twenty five, actually thirty.",
            "At 5 p.m., actually 6.",
            "I'm free Monday, sorry Tuesday is full.",
            "Thanks Bob, sorry Ann.",
            "Take the car, I mean the truck.",
        ];
        for text in samples {
            assert_eq!(clean(text), text);
        }
    }

    #[test]
    fn ordinary_sentences_lose_no_words() {
        let samples = [
            "I actually like it.",
            "It was actually five people who came.",
            "Actually, I like it.",
            "I didn't actually see Tuesday coming.",
            "You may actually march.",
            "This one actually works.",
            "No one actually won.",
            "There were 5. Actually, 6 is the limit.",
            "I am sorry about the delay.",
            "I am so sorry I missed your call.",
            "Sorry, I was late.",
            "I'm sorry, Bob.",
            "We lost by 5, sorry to say.",
            "That's what I mean.",
            "I mean what I say.",
            "Tell Ann I mean what I say.",
            "Do you know what I mean by that?",
            "I'd rather not.",
            "Stay or rather go, I don't mind.",
            "There is no wait at the bank.",
            "There was no wait on Monday.",
            "Oh wait, I forgot my keys.",
            "Please make that change.",
            "Can you make that green?",
            "Make that two copies.",
            "Don't scratch that table.",
            "I know that that is true.",
            "He had had enough.",
            "It was very very good.",
            "No no, that's fine.",
            "What it is is a mistake.",
            "I told you you were right.",
            "I gave her her book.",
            "Come in in a minute.",
            "Bye bye, see you soon.",
            "The code is 5 5 1 2.",
            "Vitamin A a day helps.",
            "I like coffee, and I like tea.",
            "It looks like rain.",
            "You know what I need.",
            "He went to the ER last night.",
            "The UM campus is large.",
            "Her error was an honest one.",
            "I said that, and I meant it.",
            "Meet me Monday or Tuesday.",
            "The red one, the blue one, and the green one.",
            "Bob, Ann, and Rob are here.",
            "We sold twenty five units at three dollars each.",
            "The server is at 192.0.2.3.",
            "Ask Dr. Smith about the test.",
            "Wait, no one told me.",
            "Is Tuesday actually okay?",
            "Is it 5 or 6?",
            "I wait no longer than an hour.",
        ];
        let words = |text: &str| -> Vec<String> { tokens(text).into_iter().map(|word| word.lower).collect() };
        for text in samples {
            assert_eq!(words(&clean(text)), words(text), "{text}");
        }
    }

    #[test]
    fn dots_inside_words_do_not_end_a_sentence() {
        for text in [
            "Meet at 5 p.m. tomorrow.",
            "Open example.com and sign in.",
            "The app uses .NET now.",
            "Bring fruit, e.g. apples.",
        ] {
            assert_eq!(clean(text), text);
        }
    }

    #[test]
    fn a_filler_takes_its_comma_with_it() {
        assert_eq!(clean("Um, so I agree."), "So I agree.");
        assert_eq!(clean("I think, um, we should go."), "I think, we should go.");
    }

    #[test]
    fn punctuation_and_questions() {
        assert_eq!(clean("hello"), "Hello.");
        assert_eq!(clean("this is good!"), "This is good!");
        assert_eq!(clean("already done?"), "Already done?");
        assert_eq!(clean("what time is it"), "What time is it?");
        assert_eq!(clean("um what is your name"), "What is your name?");
        assert_eq!(clean("is this on"), "Is this on?");
        assert_eq!(clean("can you send that"), "Can you send that?");
        assert_eq!(clean("go left. then right"), "Go left. Then right.");
        assert_eq!(clean("hello    world"), "Hello world.");
        assert_eq!(clean("hello,"), "Hello.");
        assert_eq!(clean("Have a nice day"), "Have a nice day?");
    }

    #[test]
    fn unicode_terminals_and_scripts() {
        assert_eq!(clean("नमस्ते।"), "नमस्ते।");
        assert_eq!(clean("こんにちは。"), "こんにちは。");
        assert_eq!(clean("こんにちは"), "こんにちは.");
        assert_eq!(clean("done\u{FF01}"), "Done\u{FF01}");
        assert_eq!(clean("really\u{FF1F}"), "Really\u{FF1F}");
    }

    #[test]
    fn preserves_existing_capitals_except_sentence_starts() {
        assert_eq!(clean("iPhone is here"), "IPhone is here.");
    }

    #[test]
    fn cleanup_is_stable() {
        let samples = [
            "um I I want the the report, actually the summary",
            "what time is it",
            "Tuesday, no wait Wednesday",
        ];
        for sample in samples {
            let once = clean(sample);
            assert_eq!(clean(&once), once, "{sample}");
        }
    }

    #[test]
    fn apply_can_skip_cleanup() {
        assert_eq!(apply(false, "  um hello  "), "um hello");
        assert_eq!(apply(true, "um hello"), "Hello.");
    }
}
