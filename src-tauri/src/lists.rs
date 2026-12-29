//! Lays out spoken lists by rule, without a language model.
//!
//! Only plain cues count: "first, … second, … third, …", "number one … number
//! two …", "one, … two, … three, …", "bullet …", "next item …", and "new line".
//! Every cue must start a clause. When anything looks unsure the text is
//! returned as it was, because a missed list is cheaper than broken prose.

const MAX_ITEM_WORDS: usize = 20;

const CARDINALS: [&str; 10] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
];
const ORDINALS: [&str; 10] = [
    "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth",
];
/// A cue followed by one of these is part of a sentence: "number two is Bob".
const NOT_AN_ITEM: [&str; 24] = [
    "is", "was", "are", "were", "has", "had", "have", "will", "would", "can", "could", "should",
    "of", "in", "on", "at", "to", "for", "from", "and", "or", "but", "with", "than",
];
const NOT_A_BULLET: [&str; 10] = [
    "train", "trains", "proof", "journal", "journals", "hole", "holes", "wound", "wounds", "vest",
];
const DETERMINERS: [&str; 14] = [
    "a", "an", "the", "each", "every", "this", "that", "another", "one", "no", "any", "your",
    "our", "my",
];
const ABBREVIATIONS: [&str; 12] = [
    "mr", "mrs", "ms", "dr", "st", "vs", "etc", "no", "prof", "jr", "sr", "approx",
];

struct Word<'a> {
    start: usize,
    end: usize,
    /// The word without the punctuation around it.
    core: &'a str,
    lower: String,
    /// It starts the text or follows punctuation.
    starts_clause: bool,
    /// Punctuation follows it, or the text ends.
    ends_clause: bool,
    ends_sentence: bool,
}

/// A cue: the words it covers, with any "and" or "then" before it.
struct Cue {
    start: usize,
    item: usize,
}

pub fn layout(text: &str) -> String {
    if text.contains('\n') {
        return text.to_string();
    }
    let words = split_words(text);
    line_breaks(text, &words)
        .or_else(|| numbered(text, &words))
        .or_else(|| bulleted(text, &words))
        .or_else(|| next_items(text, &words))
        .unwrap_or_else(|| text.to_string())
}

fn split_words(text: &str) -> Vec<Word<'_>> {
    let mut words: Vec<Word<'_>> = Vec::new();
    let mut starts_clause = true;
    for piece in text.split_whitespace() {
        // `piece` is a slice of `text`, so the difference is its byte offset.
        let start = piece.as_ptr() as usize - text.as_ptr() as usize;
        let core = piece.trim_matches(|ch: char| !ch.is_alphanumeric());
        let ends_clause = piece.ends_with([',', ';', ':', '.', '!', '?']);
        words.push(Word {
            start,
            end: start + piece.len(),
            core,
            lower: core.to_lowercase(),
            starts_clause,
            ends_clause,
            ends_sentence: false,
        });
        starts_clause = ends_clause;
    }
    for index in 0..words.len() {
        let word = &words[index];
        let stop = text[word.start..word.end].ends_with(['.', '!', '?'])
            && !ABBREVIATIONS.contains(&word.lower.as_str())
            && word.core.chars().count() != 1;
        let new_sentence = words
            .get(index + 1)
            .is_none_or(|next| next.core.chars().next().is_some_and(|ch| !ch.is_lowercase()));
        words[index].ends_sentence = stop && new_sentence;
    }
    if let Some(last) = words.last_mut() {
        last.ends_clause = true;
        last.ends_sentence = true;
    }
    words
}

/// Whether a cue can start at `index`, and where it does once a leading
/// "and" or "then" is counted in.
fn cue_start(words: &[Word<'_>], index: usize) -> Option<usize> {
    let mut start = index;
    while !words[start].starts_clause {
        if start == 0 || !matches!(words[start - 1].lower.as_str(), "and" | "then") {
            return None;
        }
        start -= 1;
    }
    Some(start)
}

fn begins_item(words: &[Word<'_>], index: usize) -> bool {
    words
        .get(index)
        .is_some_and(|word| !NOT_AN_ITEM.contains(&word.lower.as_str()))
}

fn numbered(text: &str, words: &[Word<'_>]) -> Option<String> {
    let is_number = |word: &Word<'_>, n: usize| {
        word.lower == CARDINALS[n] || word.lower == (n + 1).to_string()
    };
    // "Number one apples, number two pears."
    let with_label = |index: usize, n: usize| {
        let matched = words[index].lower == "number"
            && words.get(index + 1).is_some_and(|word| is_number(word, n));
        (matched && (words[index + 1].ends_clause || begins_item(words, index + 2)))
            .then_some(index + 2)
    };
    // "First, apples. Second, pears. Lastly, plums."
    let ordinal = |index: usize, n: usize| {
        let word = &words[index];
        let matched = word.lower == ORDINALS[n]
            || word.lower.strip_suffix("ly") == Some(ORDINALS[n])
            || (n >= 2 && matches!(word.lower.as_str(), "last" | "lastly" | "finally"));
        (matched && word.ends_clause).then_some(index + 1)
    };
    // "One, apples. Two, pears." The punctuation matters: "one egg, two
    // apples, three pears" gives amounts.
    let bare = |index: usize, n: usize| {
        (is_number(&words[index], n) && words[index].ends_clause).then_some(index + 1)
    };
    let cues = sequence(words, 2, with_label)
        .or_else(|| sequence(words, 3, ordinal))
        .or_else(|| sequence(words, 3, bare))?;
    render(text, words, &cues, |n| format!("{}. ", n + 1))
}

/// Finds cues that count up from one. `matches` returns the first item word.
fn sequence(
    words: &[Word<'_>],
    least: usize,
    matches: impl Fn(usize, usize) -> Option<usize>,
) -> Option<Vec<Cue>> {
    let mut cues: Vec<Cue> = Vec::new();
    for index in 0..words.len() {
        if cues.len() == CARDINALS.len() {
            break;
        }
        if let (Some(item), Some(start)) = (matches(index, cues.len()), cue_start(words, index)) {
            cues.push(Cue { start, item });
        }
    }
    (cues.len() >= least).then_some(cues)
}

fn bulleted(text: &str, words: &[Word<'_>]) -> Option<String> {
    let mut cues = Vec::new();
    for index in 0..words.len() {
        if words[index].lower != "bullet" {
            continue;
        }
        let Some(start) = cue_start(words, index) else {
            continue;
        };
        let point = !words[index].ends_clause
            && words.get(index + 1).is_some_and(|word| word.lower == "point");
        let item = index + 1 + usize::from(point);
        let named = words
            .get(item)
            .is_some_and(|word| NOT_A_BULLET.contains(&word.lower.as_str()));
        if begins_item(words, item) && !named {
            cues.push(Cue { start, item });
        }
    }
    if cues.len() < 2 {
        return None;
    }
    render(text, words, &cues, |_| "- ".into())
}

/// "Shopping list: milk. Next item, eggs. Next item, bread."
fn next_items(text: &str, words: &[Word<'_>]) -> Option<String> {
    let mut cues = Vec::new();
    for index in 1..words.len().saturating_sub(1) {
        if words[index].lower == "next" && words[index + 1].lower == "item" {
            if let Some(start) = cue_start(words, index) {
                if begins_item(words, index + 2) {
                    cues.push(Cue { start, item: index + 2 });
                }
            }
        }
    }
    if cues.len() < 2 || cues[0].start == 0 {
        return None;
    }
    // The first item has no cue. It is what follows the last colon or sentence.
    let first = (0..cues[0].start - 1)
        .rev()
        .find(|&index| words[index].ends_sentence || text[..words[index].end].ends_with(':'))
        .map_or(0, |index| index + 1);
    cues.insert(0, Cue { start: first, item: first });
    render(text, words, &cues, |_| "- ".into())
}

fn render(
    text: &str,
    words: &[Word<'_>],
    cues: &[Cue],
    mark: impl Fn(usize) -> String,
) -> Option<String> {
    let mut lines = Vec::new();
    let heading = text[..words[cues[0].start].start].trim_end();
    if !heading.is_empty() {
        let bare = heading.trim_end_matches([',', '.', ';', ':']);
        lines.push(if bare.ends_with(['!', '?']) {
            bare.to_string()
        } else {
            format!("{bare}:")
        });
    }
    let mut rest = "";
    for (n, cue) in cues.iter().enumerate() {
        let limit = cues.get(n + 1).map_or(words.len(), |next| next.start);
        let stop = (cue.item..limit).find(|&index| words[index].ends_sentence);
        let end = match (stop, n + 1 == cues.len()) {
            // Text after the last item's sentence is no longer the list.
            (Some(index), true) => {
                rest = text[words[index].end..].trim();
                index + 1
            }
            // Two sentences in one item read as prose.
            (Some(index), false) if index + 1 < limit => return None,
            _ => limit,
        };
        if end <= cue.item || end - cue.item > MAX_ITEM_WORDS {
            return None;
        }
        let item = text[words[cue.item].start..words[end - 1].end]
            .trim_end_matches([',', '.', ';', ':']);
        lines.push(format!("{}{}", mark(n), capitalize(item, words[cue.item].core)));
    }
    if !rest.is_empty() {
        lines.push(rest.to_string());
    }
    Some(lines.join("\n"))
}

/// "Dear Bob Newline, thanks for the help."
fn line_breaks(text: &str, words: &[Word<'_>]) -> Option<String> {
    let mut out = String::new();
    let mut from = 0;
    let mut index = 0;
    while index < words.len() {
        let next = words.get(index + 1).map(|word| word.lower.as_str());
        let (length, gap) = match (words[index].lower.as_str(), next) {
            ("newline", _) => (1, "\n"),
            ("new", Some("line")) => (2, "\n"),
            ("new", Some("paragraph")) => (2, "\n\n"),
            _ => (0, ""),
        };
        // The speech model writes a spoken command with a capital or after
        // punctuation, and always with punctuation behind it.
        let command = length > 0
            && words[index + length - 1].ends_clause
            && (words[index].starts_clause
                || (words[index].core.starts_with('N')
                    && !DETERMINERS.contains(&words[index - 1].lower.as_str())));
        if !command {
            index += 1;
            continue;
        }
        push_line(&mut out, &text[from..words[index].start]);
        if !out.is_empty() {
            out.truncate(out.trim_end().len());
            out.push_str(gap);
        }
        from = words[index + length - 1].end;
        index += length;
    }
    if from == 0 {
        return None;
    }
    push_line(&mut out, &text[from..]);
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_string())
}

fn push_line(out: &mut String, line: &str) {
    let line = line.trim();
    out.push_str(&capitalize(line, line.split_whitespace().next().unwrap_or("")));
}

/// Capitalizes a plain word but leaves names such as "iPhone" alone.
fn capitalize(text: &str, first_word: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if !first_word.chars().any(char::is_uppercase) => {
            first.to_uppercase().chain(chars).collect()
        }
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The samples marked "heard" are what qwen3-asr-0.6b wrote for spoken text.
    #[test]
    fn lays_out_clear_lists() {
        let samples = [
            // heard
            (
                "I need three things: first, buy milk; second, call mom; third, pay the rent.",
                "I need three things:\n1. Buy milk\n2. Call mom\n3. Pay the rent",
            ),
            // heard
            (
                "First, buy milk. Second, call mom. Third, pay the rent.",
                "1. Buy milk\n2. Call mom\n3. Pay the rent",
            ),
            // heard
            (
                "Number one apples, number two pears, number three grapes.",
                "1. Apples\n2. Pears\n3. Grapes",
            ),
            // heard
            (
                "Here is the plan: Number one, fix the bug. Number two, ship it.",
                "Here is the plan:\n1. Fix the bug\n2. Ship it",
            ),
            // heard
            (
                "Bullet milk, bullet eggs, bullet bread.",
                "- Milk\n- Eggs\n- Bread",
            ),
            // heard
            (
                "Bullet point: Fix the login page. Bullet point: Write the tests.",
                "- Fix the login page\n- Write the tests",
            ),
            // heard
            (
                "Shopping list: milk. Next item: eggs. Next item: bread.",
                "Shopping list:\n- Milk\n- Eggs\n- Bread",
            ),
            (
                "One, milk. Two, eggs. Three, bread.",
                "1. Milk\n2. Eggs\n3. Bread",
            ),
            ("1. Milk 2. Eggs 3. Bread", "1. Milk 2. Eggs 3. Bread"),
            (
                "Number 1, milk. Number 2, eggs.",
                "1. Milk\n2. Eggs",
            ),
            (
                "Firstly, open the app. Secondly, sign in. And finally, press save.",
                "1. Open the app\n2. Sign in\n3. Press save",
            ),
            (
                "First, ask Dr. Smith. Second, call the iPhone shop. Third, iPhone case.",
                "1. Ask Dr. Smith\n2. Call the iPhone shop\n3. iPhone case",
            ),
        ];
        for (spoken, expected) in samples {
            assert_eq!(layout(spoken), expected, "{spoken}");
        }
    }

    #[test]
    fn text_after_the_last_item_stays_prose() {
        assert_eq!(
            layout("First, buy milk. Second, call mom. Third, pay the rent. Then we can go out."),
            "1. Buy milk\n2. Call mom\n3. Pay the rent\nThen we can go out."
        );
    }

    #[test]
    fn line_break_commands_split_the_text() {
        // heard
        assert_eq!(
            layout("Dear Bob Newline, thanks for the help. Newline, see you soon."),
            "Dear Bob\nThanks for the help.\nSee you soon."
        );
        assert_eq!(
            layout("Hello there. New paragraph. The plan is ready."),
            "Hello there.\n\nThe plan is ready."
        );
    }

    #[test]
    fn ordinary_sentences_stay_unchanged() {
        let samples = [
            // heard
            "First of all, I want to thank everyone for coming tonight.",
            // heard
            "One or two people said it was better at first.",
            // heard
            "Please add milk and eggs to the shopping list.",
            // heard
            "I need milk, eggs, bread, and some coffee from the store.",
            // heard
            "Testing one, two, three.",
            // heard: this may give amounts, so it is not treated as a list
            "One milk, two eggs, three bread.",
            "One, two, three, go.",
            "First, second, and third place all win a prize.",
            "My first, second, and third choices were taken.",
            "First, I called the bank. Second, I went home.",
            "At first, it was slow. The second time, it was fast. The third, even faster.",
            "First, I called the bank. They were closed. Second, I went home. Third, I slept.",
            "She is number one. Number two is Bob.",
            "Number one is Ann, number two is Bob, number three is Cy.",
            "Bullet trains are fast. Bullet trains are quiet.",
            "The bullet hit the wall, and another bullet missed.",
            "Each bullet point should be short, every bullet point counts.",
            "The next item on the agenda is the budget.",
            "That was quick. Next item, the budget.",
            "We have a new line of shoes.",
            "Add a new line, then save the file.",
            "The function returns a newline, a tab, or a space.",
            "The new paragraph, I think, is better.",
            "Meet me at one, two, or three.",
            "",
            "Hello.",
            "नमस्ते।",
            "こんにちは。",
        ];
        for text in samples {
            assert_eq!(layout(text), text);
        }
    }

    #[test]
    fn long_items_and_empty_items_are_left_alone() {
        let long = "word ".repeat(MAX_ITEM_WORDS + 1);
        let text = format!("First, {}. Second, eggs. Third, bread.", long.trim());
        assert_eq!(layout(&text), text);
        let empty = "Number one, number two, number three.";
        assert_eq!(layout(empty), empty);
    }

    #[test]
    fn layout_is_stable_and_follows_cleanup() {
        let cleaned = crate::rambler::clean("um first, buy the the milk; second, call mom; third, pay rent");
        let once = layout(&cleaned);
        assert_eq!(once, "1. Buy the milk\n2. Call mom\n3. Pay rent");
        assert_eq!(layout(&once), once);
    }
}
