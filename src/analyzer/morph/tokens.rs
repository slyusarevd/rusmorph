use super::Analyzer;
use crate::analyzer::parse::{Method, Parse, Source, Spelling};

// В инициалах распознаем прописные русские буквы, кроме Ы, Ъ и Ь.
const INITIAL_LETTERS: &str = "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЭЮЯ";
const INITIALS_SCORE: f64 = 0.1;
const EXTRA_PUNCTUATION: &str = "«»—…“”„‘’–•·№";
// В каждой строке - римские обозначения для цифр 9, 4, 5 и 1 одного разряда.
// Например, в разряде сотен это CM, CD, D и C.
const ROMAN_PLACE_VALUES: [(&str, &str, char, char); 3] = [
    ("cm", "cd", 'd', 'c'),
    ("xc", "xl", 'l', 'x'),
    ("ix", "iv", 'v', 'i'),
];
const MAX_ROMAN_THOUSANDS: usize = 4;
const MAX_ROMAN_UNIT_REPETITIONS: usize = 3;
const LATIN_EXTENDED_START: char = '\u{00C0}';
const LATIN_EXTENDED_END: char = '\u{024F}';

impl Analyzer {
    pub(super) fn unit_initials<'a>(&'a self, word: &str, lower: &str, out: &mut Vec<Parse<'a>>) {
        let mut chars = word.chars();
        let (Some(letter), None) = (chars.next(), chars.next()) else {
            return;
        };
        if !INITIAL_LETTERS.contains(letter) {
            return;
        }
        let total = self.special.initials.iter().map(Vec::len).sum();
        let allowed_count = (0..total)
            .take_while(|_| crate::limits::charge(1) && crate::limits::result())
            .count();
        if allowed_count == 0 {
            return;
        }
        out.reserve_exact(allowed_count);
        let spelling = Spelling::from(lower);
        let entries = self
            .special
            .initials
            .iter()
            .flat_map(|tags| tags.iter().map(move |&tag_id| (tags, tag_id)));
        for (tags, tag_id) in entries.take(allowed_count) {
            let mut parse = self.fixed(spelling.clone(), tag_id, INITIALS_SCORE, Method::Initials);
            parse.source = Source::Initials { tags };
            out.push(parse);
        }
    }

    pub(super) fn unit_number<'a>(&'a self, lower: &str, out: &mut Vec<Parse<'a>>) -> bool {
        let unsigned = lower.strip_prefix(['-', '+']).unwrap_or(lower);
        let mut bytes = unsigned.bytes();
        let tag_id = match bytes.find(|byte| !byte.is_ascii_digit()) {
            None if !unsigned.is_empty() => self.special.numb_intg,
            // Цифры до или после разделителя можно опустить, как в ",5" и "5.".
            Some(b'.' | b',') if unsigned.len() > 1 && bytes.all(|byte| byte.is_ascii_digit()) => {
                self.special.numb_real
            }
            _ => return false,
        };
        self.push_fixed(out, lower, tag_id, 1.0, Method::Number);
        true
    }

    pub(super) fn unit_punctuation<'a>(&'a self, lower: &str, out: &mut Vec<Parse<'a>>) -> bool {
        if lower.is_empty() || !lower.chars().all(is_punctuation) {
            return false;
        }
        self.push_fixed(out, lower, self.special.pnct, 1.0, Method::Punctuation);
        true
    }

    pub(super) fn unit_roman<'a>(&'a self, lower: &str, out: &mut Vec<Parse<'a>>) {
        if is_roman_number(lower) {
            self.push_fixed(out, lower, self.special.romn, 1.0, Method::Roman);
        }
    }

    pub(super) fn unit_latin<'a>(&'a self, lower: &str, out: &mut Vec<Parse<'a>>) {
        if is_latin(lower) {
            self.push_fixed(out, lower, self.special.latn, 1.0, Method::Latin);
        }
    }

    pub(super) fn unit_unknown<'a>(&'a self, lower: &str, out: &mut Vec<Parse<'a>>) {
        self.push_fixed(out, lower, self.special.unkn, 1.0, Method::Unknown);
    }
}

fn is_punctuation(symbol: char) -> bool {
    symbol.is_ascii_punctuation() || EXTRA_PUNCTUATION.contains(symbol)
}

fn is_latin_letter(symbol: char) -> bool {
    symbol.is_ascii_alphabetic()
        || ((LATIN_EXTENDED_START..=LATIN_EXTENDED_END).contains(&symbol) && symbol.is_alphabetic())
}

fn is_russian_lowercase(symbol: char) -> bool {
    matches!(symbol, 'а'..='я' | 'ё')
}

fn is_latin(text: &str) -> bool {
    let mut symbols = text.chars();
    symbols.next().is_some_and(is_latin_letter)
        && symbols.all(|ch| is_latin_letter(ch) || ch.is_ascii_digit() || matches!(ch, '-' | '\''))
}

pub(super) fn can_predict(text: &str) -> bool {
    let has_hyphen = text.contains('-');
    text.split('-').enumerate().all(|(index, piece)| {
        if index == 0
            && has_hyphen
            && let Some(abbreviation) = piece.strip_suffix('.')
        {
            return !abbreviation.is_empty()
                && (abbreviation.chars().all(is_russian_lowercase)
                    || abbreviation.chars().all(|c| c.is_ascii_alphabetic()));
        }
        !piece.is_empty()
            && (piece.chars().all(|c| is_russian_lowercase(c) || c == '\'')
                || is_latin(piece)
                || piece.bytes().all(|c| c.is_ascii_digit()))
    })
}

fn is_roman_number(lower: &str) -> bool {
    if !matches!(
        lower.as_bytes().first(),
        Some(b'm' | b'd' | b'c' | b'l' | b'x' | b'v' | b'i')
    ) {
        return false;
    }
    let mut rest = strip_repeated(lower, 'm', MAX_ROMAN_THOUSANDS);
    for (nine, four, five, one) in ROMAN_PLACE_VALUES {
        if let Some(after) = rest.strip_prefix(nine).or_else(|| rest.strip_prefix(four)) {
            rest = after;
        } else {
            let after_five = rest.strip_prefix(five).unwrap_or(rest);
            rest = strip_repeated(after_five, one, MAX_ROMAN_UNIT_REPETITIONS);
        }
    }
    rest.is_empty()
}

fn strip_repeated(mut text: &str, digit: char, max: usize) -> &str {
    for _ in 0..max {
        let Some(after) = text.strip_prefix(digit) else {
            break;
        };
        text = after;
    }
    text
}

#[cfg(test)]
mod tests {
    use crate::LimitError::{ResultLimitExceeded, WorkLimitExceeded};
    use crate::limits::Limits;

    #[test]
    fn number_allows_omitting_either_part_of_a_decimal() {
        let morph = crate::analyzer::test_support::dictionary();
        for (word, expected) in [
            ("+17", Some("NUMB,intg")),
            ("-17.", Some("NUMB,real")),
            ("+,5", Some("NUMB,real")),
            ("1.5", Some("NUMB,real")),
            ("+", None),
            ("-.", None),
            ("1,2.3", None),
            ("3,а", None),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                morph.unit_number(word, &mut out),
                expected.is_some(),
                "{word}"
            );
            assert_eq!(
                out.first().map(|parse| parse.tag().as_str()),
                expected,
                "{word}"
            );
        }
    }

    #[test]
    fn roman_numerals_respect_place_order_and_repetition_limits() {
        for word in ["mmmmcmxcix", "cdxliv", "mmmdccclxxxviii"] {
            assert!(super::is_roman_number(word), "{word}");
        }
        for word in ["", "mmmmm", "cccc", "iiii", "iix", "ivx", "ixix", "xivя"] {
            assert!(!super::is_roman_number(word), "{word}");
        }
    }

    #[test]
    fn latin_tokens_start_with_a_letter_and_exclude_nonletters_in_the_latin_block() {
        for word in ["été", "a-1", "d'artagnan"] {
            assert!(super::is_latin(word), "{word}");
        }
        for word in ["1a", "'a", "×", "a÷b", "aб"] {
            assert!(!super::is_latin(word), "{word}");
        }
    }

    #[test]
    fn fixed_results_respect_zero_and_exact_budgets() {
        let morph = crate::analyzer().unwrap();
        for (word, count) in [
            ("123", 1),
            ("1,5", 1),
            ("!", 1),
            ("абв?", 1),
            ("abc", 1),
            ("XIV", 2),
        ] {
            for quota in 0..=count {
                let result = Limits {
                    max_results: quota,
                    ..Limits::default()
                }
                .run(|| morph.parse(word));
                if quota < count {
                    assert!(
                        matches!(result, Err(ResultLimitExceeded)),
                        "{word}, {quota}: {result:?}"
                    );
                } else {
                    assert_eq!(result.unwrap().unwrap().len(), count, "{word}");
                }
            }
        }
        // Следующий запрос в том же потоке должен завершиться успешно.
        assert_eq!(morph.parse("123").unwrap().len(), 1);
    }

    #[test]
    fn hyphen_adverb_spends_a_result_after_its_base() {
        let morph = crate::analyzer::test_support::dictionary();
        let base_count = morph.parse_raw("новому").len();
        for quota in [base_count, base_count + 1] {
            let mut out = Vec::new();
            let result = Limits {
                max_results: quota,
                ..Limits::default()
            }
            .run(|| {
                morph.unit_hyphen_adverb("по-новому", 0, &mut out);
            });
            if quota == base_count {
                assert_eq!(result, Err(ResultLimitExceeded));
                assert!(out.is_empty());
            } else {
                result.unwrap();
                assert_eq!(out.len(), 1);
                assert_eq!(out[0].method(), crate::Method::HyphenAdverb);
            }
        }
    }

    #[test]
    fn initials_only_reserve_for_permitted_results() {
        let morph = crate::analyzer::test_support::dictionary();
        for (max_work, max_results, count, error) in [
            (0, 0, 0, WorkLimitExceeded),
            (1, 0, 0, ResultLimitExceeded),
            (1, 1, 1, WorkLimitExceeded),
            (2, 1, 1, ResultLimitExceeded),
        ] {
            let mut out = Vec::new();
            let result = Limits {
                max_work,
                max_results,
            }
            .run(|| morph.unit_initials("Ё", "ё", &mut out));
            assert_eq!(result, Err(error));
            assert_eq!(out.len(), count);
            if count == 0 {
                assert_eq!(out.capacity(), 0);
            }
        }
    }
}
