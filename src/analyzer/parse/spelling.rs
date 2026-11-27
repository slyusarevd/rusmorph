use std::ops::Deref;
use std::sync::Arc;

// Русские буквы от 'а' до 'я' идут в Unicode подряд. Последняя ячейка отведена букве U+0451.
const ALPHABET: &str = "абвгдежзийклмнопрстуфхцчшщъыьэюяё";
const LETTERS: usize = ALPHABET.len() / 2;

// В UTF-8 каждая строчная русская буква занимает два байта.
const fn letter_pairs() -> [u8; 4 * LETTERS * LETTERS] {
    let alphabet = ALPHABET.as_bytes();
    let mut pairs = [0; 4 * LETTERS * LETTERS];
    let mut pair = 0;
    while pair < LETTERS * LETTERS {
        let first = 2 * (pair / LETTERS);
        let second = 2 * (pair % LETTERS);
        let at = 4 * pair;
        pairs[at] = alphabet[first];
        pairs[at + 1] = alphabet[first + 1];
        pairs[at + 2] = alphabet[second];
        pairs[at + 3] = alphabet[second + 1];
        pair += 1;
    }
    pairs
}

const PAIRS: &str = match std::str::from_utf8(&letter_pairs()) {
    Ok(text) => text,
    Err(_) => panic!("недопустимая пара букв"),
};

#[inline]
fn letter_index(letter: char) -> Option<usize> {
    match letter {
        'а'..='я' => Some((letter as u32 - 'а' as u32) as usize),
        'ё' => Some(LETTERS - 1),
        _ => None,
    }
}

#[inline]
fn short_spelling(text: &str) -> Option<&'static str> {
    if !matches!(text.len(), 2 | 4) {
        return None;
    }
    let mut chars = text.chars();
    let first = letter_index(chars.next()?)?;
    if text.len() == 2 {
        return Some(&ALPHABET[2 * first..2 * first + 2]);
    }
    let second = letter_index(chars.next()?)?;
    let at = 4 * (first * LETTERS + second);
    Some(&PAIRS[at..at + 4])
}

// Для одной или двух строчных русских букв берем срез статической таблицы.
// Остальные строки храним в Arc, чтобы повторно использовать их в нескольких разборах.
#[derive(Clone)]
pub(in crate::analyzer) enum Spelling {
    Short(&'static str),
    Shared(Arc<str>),
}

impl Spelling {
    pub(super) fn to_arc(&self) -> Arc<str> {
        match self {
            Self::Short(text) => Arc::from(*text),
            Self::Shared(text) => Arc::clone(text),
        }
    }
}

impl From<&str> for Spelling {
    #[inline]
    fn from(text: &str) -> Self {
        match short_spelling(text) {
            Some(word) => Self::Short(word),
            None => Self::Shared(Arc::from(text)),
        }
    }
}

impl From<String> for Spelling {
    fn from(text: String) -> Self {
        Self::from(text.as_str())
    }
}

impl Deref for Spelling {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        match self {
            Self::Short(text) => text,
            Self::Shared(text) => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::short_spelling;

    #[test]
    fn short_spellings_preserve_the_exact_input() {
        let letters = ('а'..='я').chain(['ё']);
        for first in letters.clone() {
            let word = first.to_string();
            assert_eq!(short_spelling(&word), Some(word.as_str()));
            for second in letters.clone() {
                let word = format!("{first}{second}");
                assert_eq!(short_spelling(&word), Some(word.as_str()));
            }
        }
        for word in ["", "яёё", "aб", "aаx", "аxx", "Я", "é", "😀"] {
            assert_eq!(short_spelling(word), None);
        }
    }
}
