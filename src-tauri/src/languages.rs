use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Language {
    pub name: String,
    pub code: String,
}

static LANGS: LazyLock<Vec<Language>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../shared/languages.json"))
        .expect("shared language list is valid JSON")
});

pub fn all() -> &'static [Language] {
    LANGS.as_slice()
}

pub fn filter(query: &str) -> Vec<Language> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return all().to_vec();
    }
    all()
        .iter()
        .filter(|lang| {
            lang.name.to_lowercase().contains(&q) || lang.code.to_lowercase().contains(&q)
        })
        .cloned()
        .collect()
}

pub fn is_well_formed_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.len() < 2 || first.len() > 8 || !first.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|part| {
        (2..=8).contains(&part.len()) && part.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_matches_the_reference_set() {
        let langs = all();
        assert!(langs.len() >= 46, "got {}", langs.len());
        assert!(langs.iter().any(|lang| lang.code == "hi-Latn"));
        assert!(langs.iter().any(|lang| lang.code == "en-US"));
        assert!(langs.iter().any(|lang| lang.name.contains("मराठी")));
        let mut codes: Vec<&str> = langs.iter().map(|lang| lang.code.as_str()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), langs.len());
    }

    #[test]
    fn search_finds_hinglish_and_scripts() {
        let hinglish = filter("hing");
        assert_eq!(hinglish.len(), 1);
        assert_eq!(hinglish[0].code, "hi-Latn");

        let marathi = filter("मराठी");
        assert_eq!(marathi.len(), 1);
        assert_eq!(marathi[0].code, "mr-IN");

        let chinese = filter("zh");
        assert!(chinese.iter().any(|lang| lang.code == "zh-CN"));
        assert!(chinese.iter().any(|lang| lang.code == "zh-TW"));

        assert_eq!(filter("   ").len(), all().len());
    }

    #[test]
    fn language_tags() {
        assert!(is_well_formed_tag("en-US"));
        assert!(is_well_formed_tag("hi-Latn"));
        assert!(is_well_formed_tag("en"));
        assert!(!is_well_formed_tag(""));
        assert!(!is_well_formed_tag("e"));
        assert!(!is_well_formed_tag("en-"));
        assert!(!is_well_formed_tag("123"));
    }
}
