pub(crate) enum CasePattern {
    Lower,
    Upper,
    Capitalized,
    // Позиции прописных букв берем из образца.
    Mixed,
}

pub(crate) fn case_pattern(word: &str) -> CasePattern {
    let mut letters = word.chars().filter(|c| c.is_alphabetic());
    // Текст без букв считается строчным.
    if letters.clone().all(char::is_lowercase) {
        return CasePattern::Lower;
    }
    // Одиночная прописная буква тоже подходит под этот образец.
    let mut capitalized = letters.clone();
    if capitalized.next().is_some_and(char::is_uppercase) && capitalized.all(char::is_lowercase) {
        return CasePattern::Capitalized;
    }
    if letters.all(char::is_uppercase) {
        return CasePattern::Upper;
    }
    CasePattern::Mixed
}

fn is_valid_initial(letters: &str) -> bool {
    (1..=2).contains(&letters.chars().count()) && letters.chars().all(char::is_alphabetic)
}

pub(crate) fn is_initials(word: &str) -> bool {
    initial_count(word) > 0
}

// Считаем инициалы только в целой записи: "А.П." дает 2, "А.П" дает 0.
pub(super) fn initial_count(word: &str) -> usize {
    let Some(initials) = word.strip_suffix('.') else {
        return 0;
    };
    let mut count = 0;
    for letters in initials.split('.') {
        if !is_valid_initial(letters) {
            return 0;
        }
        count += 1;
    }
    count
}

pub(crate) fn is_vowel(letter: char) -> bool {
    "аеёиоуыэюя".contains(letter)
}

pub(crate) fn last_word<'t>(text: &'t str, separators: &[char]) -> &'t str {
    text.rsplit(separators).next().unwrap_or(text)
}

// Пишет каждую часть слова с большой буквы, например "анна-мария" становится "Анна-Мария".
fn capitalize_parts(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for part in word.split_inclusive('-') {
        let mut letters = part.chars();
        if let Some(first) = letters.next() {
            out.extend(first.to_uppercase());
            out.push_str(letters.as_str());
        }
    }
    out
}

// Если в исходном слове буква е писалась без точек или вовсе не встречалась,
// убирает две точки у этой буквы и в падежной форме. Регистр сохраняется.
pub(crate) fn keep_user_ye(original: &str, inflected: String) -> String {
    if original.contains(['ё', 'Ё']) || !inflected.contains(['ё', 'Ё']) {
        inflected
    } else {
        let mut text = String::with_capacity(inflected.len());
        text.extend(inflected.chars().map(|letter| match letter {
            'ё' => 'е',
            'Ё' => 'Е',
            other => other,
        }));
        text
    }
}

pub(crate) fn restore_case(sample: &str, word: &str) -> String {
    if sample.contains('-') && sample.matches('-').count() == word.matches('-').count() {
        return sample
            .split('-')
            .zip(word.split('-'))
            .map(|(sample_part, word_part)| restore_case(sample_part, word_part))
            .collect::<Vec<_>>()
            .join("-");
    }
    match case_pattern(sample) {
        CasePattern::Lower => word.to_lowercase(),
        CasePattern::Upper => word.to_uppercase(),
        CasePattern::Capitalized => capitalize_parts(word),
        CasePattern::Mixed => {
            let mut sample_symbols = sample.chars();
            let mut out = String::with_capacity(word.len());
            for symbol in word.chars() {
                if sample_symbols.next().is_some_and(char::is_uppercase) {
                    out.extend(symbol.to_uppercase());
                } else {
                    out.extend(symbol.to_lowercase());
                }
            }
            out
        }
    }
}
