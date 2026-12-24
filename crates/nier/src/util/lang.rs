#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    French,
    English,
}

const FRENCH: &[&str] = &[
    "le", "la", "les", "un", "une", "des", "du", "de", "et", "ou", "je", "tu", "il", "que", "qui", "est", "sur", "dans", "pour", "avec", "ce", "cette", "ces", "ton", "ta", "tes", "mon", "ma", "mes", "pas", "ne", "au", "aux", "en", "veux", "on", "nous", "vous",
    "se", "son", "sa", "ses", "plus", "faut", "dois", "peux",
];
const ENGLISH: &[&str] = &[
    "the", "a", "an", "of", "and", "or", "i", "you", "it", "that", "this", "is", "are", "on", "for", "with", "to", "your", "my", "not", "do", "does", "want", "me", "should", "shall", "would", "can", "be", "we", "which", "what", "when", "these", "those", "from", "have",
    "keep",
];

/// The language of a sentence by its small words; None when they do not clearly name one.
pub fn of(text: &str) -> Option<Lang> {
    let lower = text.to_lowercase();
    let count = |list: &[&str]| lower.split(|c: char| !c.is_alphabetic()).filter(|w| list.contains(w)).count();
    let (french, english) = (count(FRENCH), count(ENGLISH));
    if french >= 2 && french > 2 * english {
        Some(Lang::French)
    } else if english >= 2 && english > 2 * french {
        Some(Lang::English)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_words_name_the_language_and_doubt_names_none() {
        assert_eq!(of("Want me to write that script and the recovery page?"), Some(Lang::English));
        assert_eq!(of("Veux-tu que je lance le test complet ?"), Some(Lang::French));
        assert_eq!(of("Je merge la branche feature/the-new-one dans main ?"), Some(Lang::French));
        assert_eq!(of("Deploy?"), None);
        assert_eq!(of(""), None);
    }
}
