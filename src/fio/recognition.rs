//! Определение роли каждого слова в записи ФИО.

use std::sync::LazyLock;

use super::gender::{frequent_name_gender, part_gender, possessive_surname_gender};
use super::parse_cache::ParseCache;
use super::text::{initial_count, is_initials, is_vowel, last_word};
use super::{
    DeclensionModel, Error, Fio, Gender, Notice, NoticeKind, Part, PartKind, TURKIC_DAUGHTER_WORDS,
    TURKIC_SON_WORDS, ends_with_any, inflected_as, is_patronymic_like, is_turkic_patronymic,
};
use crate::dict::{NameGender, NameInfo, NameKind};
use crate::{Analyzer, Grammeme, Method};

impl Fio {
    /// Распознает части ФИО, сохраняя их порядок.
    /// При [`Gender::Unknown`] пытается определить пол.
    ///
    /// Передайте ФИО в именительном падеже. Метод проверяет символы и структуру записи.
    /// Если роли частей известны, используйте [`Fio::from_parts`].
    ///
    /// # Ошибки
    ///
    /// - [`Error::Empty`], если строка пуста или состоит из пробелов.
    /// - [`Error::Fio`], если в записи есть недопустимые символы, ее длина превышает 300 символов
    ///   (`char`) или в ней больше трех частей. Перед подсчетом частей анализатор объединяет частицы
    ///   со следующим словом, а распознанные части тюркского отчества - в одно отчество.
    /// - [`Error::Limit`], если превышен лимит анализа.
    pub fn parse(morph: &Analyzer, text: &str, hint: Gender) -> Result<Fio, Error> {
        crate::limits::Limits::default()
            .run(|| Fio::parse_words(&ParseCache::new(morph), text, hint))
            .map_err(Error::Limit)?
    }

    fn parse_words(morph: &ParseCache<'_>, text: &str, hint: Gender) -> Result<Fio, Error> {
        super::validation::validate_text(text)?;
        let mut tokens = part_texts(morph, text);
        let compact = split_compact_initials(&mut tokens)?;
        let tokens: Vec<_> = tokens
            .into_iter()
            .map(|text| ScoredPart::new(morph, text))
            .collect();
        use PartKind::{FirstName, Patronymic, Surname};
        let (order, declension): (&[PartKind], _) = if let Some((first, length)) = compact {
            let order: &[PartKind] = match (first, length, tokens.len()) {
                (_, _, 2) => &[FirstName, Patronymic],
                (0, 2, 3) => &[FirstName, Patronymic, Surname],
                _ => &[Surname, FirstName, Patronymic],
            };
            (
                order,
                DeclensionModel::CompactInitials {
                    first,
                    last: first + length - 1,
                },
            )
        } else {
            let declension = if is_east_asian(morph, &tokens) {
                DeclensionModel::EastAsian
            } else {
                DeclensionModel::DetectedParts
            };
            (most_likely_order(morph, &tokens)?, declension)
        };
        let mut layout_notices = Vec::new();
        let mut parts = Vec::with_capacity(tokens.len());
        for (index, (token, &kind)) in tokens.into_iter().zip(order).enumerate() {
            let inflection_kind = inflected_as(kind, &token.lower);
            if token.needs_layout_notice(morph, inflection_kind) {
                layout_notices.push(Notice::new(NoticeKind::LayoutGuessed, token.text.as_str()));
            }
            let detected_kind = match declension {
                // Первое слово - фамилия, остальные составляют имя ("Ким Чен Ын").
                DeclensionModel::EastAsian if index == 0 => PartKind::Surname,
                DeclensionModel::EastAsian => PartKind::FirstName,
                _ if token.scores.is_patronymic_lexical => kind,
                _ => inflection_kind,
            };
            append_part(&mut parts, Part::new(detected_kind, token.text));
        }
        let mut fio = Fio::from_parts_cached(morph, parts, declension, hint);
        fio.notices.splice(0..0, layout_notices);
        Ok(fio)
    }
}

// Возвращает начало и длину слитной группы, чтобы сохранить пробелы при склонении.
fn split_compact_initials(tokens: &mut Vec<String>) -> Result<Option<(usize, usize)>, Error> {
    let mut group = None;
    let mut part_count = tokens.len();
    for (index, token) in tokens.iter().enumerate() {
        let initials = initial_count(token);
        if initials > 1 {
            group = Some((index, initials));
            part_count += initials - 1;
        }
    }
    if part_count > MAX_PARTS {
        return Err(Error::Fio(format!("слишком много слов: {part_count}")));
    }
    // Две слитные группы дали бы как минимум четыре части.
    if let Some((index, _)) = group {
        let joined = std::mem::take(&mut tokens[index]);
        tokens.splice(
            index..=index,
            joined.split_inclusive('.').map(str::to_owned),
        );
    }
    Ok(group)
}

// Объединяет соседние слова, распознанные как имя.
fn append_part(parts: &mut Vec<Part>, part: Part) {
    if let Some(previous) = parts.last_mut()
        && previous.kind == PartKind::FirstName
        && part.kind == PartKind::FirstName
    {
        previous.text.push(' ');
        previous.text.push_str(&part.text);
    } else {
        parts.push(part);
    }
}

const EAST_ASIAN_SURNAMES: [&str; 17] = [
    "ким", "пак", "ли", "чой", "чхве", "хан", "юн", "мун", "чон", "кан", "ан", "си", "мао", "дэн",
    "ху", "хо", "ван",
];

fn is_east_asian(morph: &ParseCache<'_>, tokens: &[ScoredPart]) -> bool {
    if let [surname, given] = tokens
        && surname.lower == "ван"
        && looks_like_chinese_syllable(&given.lower)
    {
        return true;
    }
    tokens.len() >= 2
        && EAST_ASIAN_SURNAMES.contains(&tokens[0].lower.as_str())
        && !tokens[1..].iter().any(|token| {
            let lower = token.lower.as_str();
            is_initials(lower)
                || is_patronymic_like(lower)
                || lower.contains([' ', '-'])
                || frequent_name_gender(morph, lower).is_some()
                || (tokens.len() == 2 && is_dictionary_first_name(morph, lower))
        })
}

fn is_dictionary_first_name(morph: &ParseCache<'_>, lower: &str) -> bool {
    morph.parse(lower).iter().any(|parse| {
        let tag = parse.tag();
        parse.is_known()
            && tag.contains(Grammeme::Name)
            && tag.contains(Grammeme::Nomn)
            && tag.contains(Grammeme::Sing)
    })
}

// После "Ван" отличаем односложные "Ян" и "Цзин" от второй части фамилии "Ван Аллен".
// Проверяем число гласных и возможное окончание китайского слога в русской записи.
fn looks_like_chinese_syllable(word: &str) -> bool {
    word.chars().all(|c| matches!(c, 'а'..='я' | 'ё'))
        && word.chars().filter(|&c| is_vowel(c)).count() == 1
        && (word.ends_with(is_vowel) || word.ends_with(['й', 'н']) || word.ends_with("нь"))
}

const PARTICLES: [&str; 14] = [
    "де", "ван", "фон", "дер", "ден", "ле", "ла", "эль", "аль", "бен", "ибн", "да", "ди", "дю",
];

fn is_turkic_patronymic_word(lower: &str) -> bool {
    TURKIC_SON_WORDS.contains(&lower) || TURKIC_DAUGHTER_WORDS.contains(&lower)
}

const GENDERLESS_SURNAME_ENDINGS: [&str; 5] = ["ко", "ых", "их", "ук", "юк"];

fn is_surname_like(lower: &str) -> bool {
    possessive_surname_gender(lower) != Gender::Unknown
        || ends_with_any(lower, &GENDERLESS_SURNAME_ENDINGS)
}

static FIRST_NAME_PRIORITY: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    crate::rules::FIO_FIRST_NAME_PRIORITY
        .rows(&["имя"], 1)
        .map(|(_, columns)| columns[0])
        .collect()
});

const DEFAULT_SURNAME_SCORE: i32 = 1;

const DICTIONARY_MARK_WEIGHT: i32 = 3;

const PATRONYMIC_ENDING_WEIGHT: i32 = 4;

const SURNAME_ENDING_WEIGHT: i32 = 2;

const PARTICLE_WEIGHT: i32 = 5;

const FREQUENT_NAME_WEIGHT: i32 = 4;

#[derive(Default)]
struct Scores {
    surname: i32,
    name: i32,
    patronymic: i32,
    is_surname_attested: bool,
    is_name_attested: bool,
    is_hyphenated_homonym: bool,
    // Для этого признака достаточно характерного окончания отчества.
    is_patronymic_attested: bool,
    // Отчество распознано по словарю, базе имен, инициалу или тюркской форме.
    is_patronymic_lexical: bool,
}

impl Scores {
    fn get(&self, kind: PartKind) -> i32 {
        match kind {
            PartKind::Surname => self.surname,
            PartKind::FirstName => self.name,
            PartKind::Patronymic => self.patronymic,
        }
    }

    fn is_attested(&self, kind: PartKind) -> bool {
        match kind {
            PartKind::Surname => self.is_surname_attested,
            PartKind::FirstName => self.is_name_attested,
            PartKind::Patronymic => self.is_patronymic_attested,
        }
    }
}

struct ScoredPart {
    text: String,
    lower: String,
    scores: Scores,
}

impl ScoredPart {
    fn new(morph: &ParseCache<'_>, text: String) -> Self {
        let lower = text.to_lowercase();
        let scores = classify(morph, &lower);
        Self {
            text,
            lower,
            scores,
        }
    }

    fn needs_layout_notice(&self, morph: &ParseCache<'_>, kind: PartKind) -> bool {
        if !self.scores.is_attested(kind) {
            return true;
        }
        if !self.scores.is_hyphenated_homonym {
            return false;
        }
        match kind {
            PartKind::Surname => consistently_parses_as(morph, &self.lower, Grammeme::Name),
            PartKind::FirstName => consistently_parses_as(morph, &self.lower, Grammeme::Surn),
            PartKind::Patronymic => false,
        }
    }
}

fn classify(morph: &ParseCache<'_>, lower: &str) -> Scores {
    let base = last_word(lower, &[' ', '-']);
    let mut scores = Scores {
        surname: DEFAULT_SURNAME_SCORE,
        ..Default::default()
    };
    let mut has_dict_name = false;
    let mut has_dict_surname = false;
    let mut has_dict_patronymic = false;
    for parse in morph.parse(base).iter() {
        if !parse.is_known() {
            continue;
        }
        let tag = parse.tag();
        has_dict_name |= tag.contains(Grammeme::Name);
        has_dict_surname |= tag.contains(Grammeme::Surn);
        has_dict_patronymic |= tag.contains(Grammeme::Patr);
    }
    if has_dict_name {
        scores.name += DICTIONARY_MARK_WEIGHT;
    }
    if has_dict_surname {
        scores.surname += DICTIONARY_MARK_WEIGHT;
    }
    if has_dict_patronymic {
        scores.patronymic += DICTIONARY_MARK_WEIGHT;
    }
    let is_initials = is_initials(base);
    scores.is_name_attested = has_dict_name || is_initials;
    scores.is_surname_attested = has_dict_surname;
    scores.is_patronymic_attested =
        has_dict_patronymic || is_initials || is_turkic_patronymic(lower);
    scores.is_patronymic_lexical = scores.is_patronymic_attested;
    let names = morph.names();
    let dictionary_weight = |kind, spelling: &str| {
        names
            .lookup_normalized_raw(kind, spelling)
            .map_or(0, |entry: NameInfo| 1 + i32::from(entry.frequency_class))
    };
    let mut name_weight = dictionary_weight(NameKind::FirstName, base);
    let mut surname_weight = dictionary_weight(NameKind::Surname, base);
    if lower.contains('-') {
        let full_name = dictionary_weight(NameKind::FirstName, lower);
        let full_surname = dictionary_weight(NameKind::Surname, lower);
        scores.is_hyphenated_homonym = full_name > 0 && full_surname > 0;
        if full_name > 0 && full_name == full_surname {
            let shared_gain = (full_name - name_weight.max(surname_weight)).max(0);
            name_weight += shared_gain;
            surname_weight += shared_gain;
            scores.is_name_attested = true;
            scores.is_surname_attested = true;
        } else {
            if full_name > name_weight
                && (full_surname > 0 || !consistently_parses_as(morph, lower, Grammeme::Surn))
            {
                name_weight = full_name;
            }
            if full_surname > surname_weight
                && (full_name > 0 || !consistently_parses_as(morph, lower, Grammeme::Name))
            {
                surname_weight = full_surname;
            }
        }
    }
    scores.is_name_attested |= name_weight > 0;
    scores.is_surname_attested |= surname_weight > 0;
    let patronymic_weight = dictionary_weight(NameKind::Patronymic, base);
    scores.name += name_weight;
    scores.surname += surname_weight;
    scores.patronymic += patronymic_weight;
    scores.is_patronymic_attested |= patronymic_weight > 0;
    scores.is_patronymic_lexical |= patronymic_weight > 0;

    if is_patronymic_like(base) && (!is_turkic_patronymic_word(base) || is_patronymic_like(lower)) {
        scores.patronymic += PATRONYMIC_ENDING_WEIGHT;
        scores.is_patronymic_attested = true;
    }
    // Для распространенного имени не учитываем окончание как признак фамилии.
    if is_surname_like(base) && name_weight < FREQUENT_NAME_WEIGHT {
        scores.surname += SURNAME_ENDING_WEIGHT;
    }
    let has_particle = lower.contains(' ') && !is_turkic_patronymic_word(base);
    if has_particle {
        scores.surname += PARTICLE_WEIGHT;
        scores.is_surname_attested = true;
    }
    scores
}

fn consistently_parses_as(morph: &ParseCache<'_>, word: &str, role: Grammeme) -> bool {
    let parses = morph.parse(word);
    !parses.is_empty()
        && parses.iter().all(|parse| {
            (parse.is_known() || parse.method() == Method::KnownSuffix)
                && parse.tag().contains(role)
        })
}

const MAX_PARTS: usize = 3;

fn part_texts(morph: &ParseCache<'_>, text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let is_particle = |word: &str| PARTICLES.contains(&word.to_lowercase().as_str());
    let mut tokens: Vec<String> = Vec::new();
    let mut start = 0;
    if van_is_separate_surname(morph, &words) {
        tokens.push(words[0].to_owned());
        start = 1;
    }
    while start < words.len() {
        let mut end = start;
        while end + 1 < words.len() && is_particle(words[end]) && initial_count(words[end + 1]) < 2
        {
            end += 1;
        }
        tokens.push(words[start..=end].join(" "));
        start = end + 1;
    }
    merge_turkic_patronymics(morph, tokens)
}

fn van_is_separate_surname(morph: &ParseCache<'_>, words: &[&str]) -> bool {
    let [van, given, rest @ ..] = words else {
        return false;
    };
    if words.len() > MAX_PARTS || van.len() != "ван".len() || van.to_lowercase() != "ван" {
        return false;
    }
    let lower = given.to_lowercase();
    if is_initials(&lower) {
        return true;
    }
    let names = morph.names();
    let Some(name) = names.lookup_normalized_raw(NameKind::FirstName, &lower) else {
        return false;
    };
    // У редкого многосложного написания приоритет у составной фамилии ("Ван Аллен").
    // Имя может подтверждаться отчеством либо словарным разбором и частотностью.
    let likely_given_name = looks_like_chinese_syllable(&lower)
        || rest
            .first()
            .is_some_and(|last| is_patronymic_like(&last.to_lowercase()))
        || (frequent_name_gender(morph, &lower).is_some()
            && is_dictionary_first_name(morph, &lower));
    likely_given_name
        && !PARTICLES.contains(&lower.as_str())
        && (lower.chars().count() == 1
            || names
                .lookup_normalized_raw(NameKind::Surname, &lower)
                .is_none_or(|surname| name.frequency_class > surname.frequency_class))
}

fn merge_turkic_patronymics(morph: &ParseCache<'_>, tokens: Vec<String>) -> Vec<String> {
    let token_count = tokens.len();
    let mut merged: Vec<String> = Vec::with_capacity(token_count);
    for (token_index, token) in tokens.into_iter().enumerate() {
        let merged_len = merged.len();
        let lower = token.to_lowercase();
        let is_surname_after_patronymic = |prev: &str| {
            merged_len == 2
                && token_index + 1 == token_count
                && token.starts_with(char::is_uppercase)
                && token.chars().any(char::is_lowercase)
                && is_patronymic_like(&prev.to_lowercase())
        };
        let is_patronymic_part = matches!(lower.as_str(), "оглы" | "кызы")
            || (is_turkic_patronymic_word(&lower)
                && (merged_len >= 3 || follows_given_names(morph, &merged)));
        match merged.last_mut() {
            Some(prev)
                if is_patronymic_part
                    && !is_surname_after_patronymic(prev)
                    && initial_count(prev) < 2 =>
            {
                prev.push(' ');
                prev.push_str(&token);
            }
            _ => merged.push(token),
        }
    }
    merged
}

// В короткой записи последнему слову может соответствовать фамилия ("Мария Оглу").
// Для чтения "Али Гусейн оглу" проверяем имя отца и предшествующее личное имя.
fn follows_given_names(morph: &ParseCache<'_>, parts: &[String]) -> bool {
    let Some((father, prefix)) = parts.split_last() else {
        return false;
    };
    let father = father.to_lowercase();
    let scores = classify(morph, &father);
    scores.is_name_attested
        && part_gender(morph, PartKind::FirstName, &father) != Gender::Female
        && prefix.first().is_none_or(|first| {
            let scores = classify(morph, &first.to_lowercase());
            scores.is_name_attested && scores.name >= scores.surname
        })
}

fn prefer_single_first_name(morph: &ParseCache<'_>, token: &ScoredPart) -> bool {
    if FIRST_NAME_PRIORITY
        .binary_search(&token.lower.as_str())
        .is_err()
    {
        return false;
    }
    if token.lower.contains('-') {
        // Составное имя должно быть известно целиком и только в роли имени.
        let names = morph.names();
        return names
            .lookup_normalized_raw(NameKind::FirstName, &token.lower)
            .is_some()
            && names
                .lookup_normalized_raw(NameKind::Surname, &token.lower)
                .is_none()
            && names
                .lookup_normalized_raw(NameKind::Patronymic, &token.lower)
                .is_none();
    }
    token.scores.surname == DEFAULT_SURNAME_SCORE
        && token.scores.name == token.scores.surname
        && token.scores.patronymic < token.scores.name
}

// Выбирает допустимый порядок с наибольшей суммой оценок.
fn most_likely_order(
    morph: &ParseCache<'_>,
    tokens: &[ScoredPart],
) -> Result<&'static [PartKind], Error> {
    use PartKind::*;
    if let [token] = tokens
        && prefer_single_first_name(morph, token)
    {
        return Ok(&[FirstName]);
    }
    // При равных оценках выбирается первый порядок из списка.
    let orders: &[&'static [PartKind]] = match tokens.len() {
        1 => &[&[Surname], &[FirstName], &[Patronymic]],
        2 => &[
            &[Surname, FirstName],
            &[FirstName, Surname],
            &[FirstName, Patronymic],
            &[Patronymic, FirstName],
            &[Surname, Patronymic],
            &[Patronymic, Surname],
        ],
        _ => &[
            &[Surname, FirstName, Patronymic],
            &[FirstName, Patronymic, Surname],
            &[FirstName, Surname, Patronymic],
            &[Surname, Patronymic, FirstName],
            &[Patronymic, Surname, FirstName],
            &[Patronymic, FirstName, Surname],
        ],
    };
    // Рядом с распространенным женским именем слово на "-ич" может быть фамилией.
    let conflicts_with_name = |patronymic: &ScoredPart, other: &ScoredPart| {
        patronymic.lower.ends_with("ич")
            && frequent_name_gender(morph, &other.lower) == Some(NameGender::Female)
            && part_gender(morph, FirstName, &other.lower) == Gender::Female
    };
    let excluded_patronymic = match tokens {
        [first, second] => [
            first.scores.is_patronymic_lexical && conflicts_with_name(first, second),
            conflicts_with_name(second, first),
        ],
        _ => [false; 2],
    };
    let mut best = None;
    let mut best_with_surname_at_edge = None;
    for &order in orders {
        if order.iter().zip(tokens).any(|(&kind, token)| {
            kind != Patronymic && token.lower.contains(' ') && is_turkic_patronymic(&token.lower)
        }) {
            continue;
        }
        if tokens.len() == 2
            && let Some(index) = order.iter().position(|&kind| kind == Patronymic)
            && (excluded_patronymic[index]
                || (order != [FirstName, Patronymic]
                    && !tokens[index].scores.is_patronymic_lexical))
        {
            continue;
        }
        let total: i32 = order
            .iter()
            .zip(tokens)
            .map(|(&kind, token)| token.scores.get(kind))
            .sum();
        let supported_pair = matches!(order, [FirstName, Surname] | [Surname, FirstName])
            && order
                .iter()
                .zip(tokens)
                .all(|(&kind, token)| token.scores.is_attested(kind));
        let rank = (total, supported_pair);
        if best.is_none_or(|(best_rank, _)| rank > best_rank) {
            best = Some((rank, order));
        }
        if order.len() == 3
            && order[1] != Surname
            && best_with_surname_at_edge.is_none_or(|(best_rank, _)| rank > best_rank)
        {
            best_with_surname_at_edge = Some((rank, order));
        }
    }
    // Фамилия может стоять между именем и отчеством. Если предполагаемое отчество
    // само читается как имя, выбираем порядок, где обе части имени стоят рядом.
    if let Some((_, order @ [_, Surname, _])) = best
        && let Some(index) = order.iter().position(|&kind| kind == Patronymic)
        && !tokens[index].scores.is_patronymic_lexical
        && inflected_as(Patronymic, &tokens[index].lower) == FirstName
    {
        best = best_with_surname_at_edge;
    }
    best.map(|(_, order)| order)
        .ok_or_else(|| Error::Fio("не удалось определить совместимые роли частей ФИО".into()))
}

#[cfg(test)]
mod tests {
    use super::{Fio, Gender, Part, PartKind};

    #[test]
    fn van_as_surname_or_particle() {
        use PartKind::{FirstName, Surname};

        let morph = crate::analyzer().unwrap();
        for (text, expected) in [
            (
                "Ван И",
                vec![Part::new(Surname, "Ван"), Part::new(FirstName, "И")],
            ),
            (
                "Ван Ян",
                vec![Part::new(Surname, "Ван"), Part::new(FirstName, "Ян")],
            ),
            ("Ван Гог", vec![Part::new(Surname, "Ван Гог")]),
            (
                "Ван И Бо",
                vec![Part::new(Surname, "Ван"), Part::new(FirstName, "И Бо")],
            ),
            ("Ван Дамм", vec![Part::new(Surname, "Ван Дамм")]),
            (
                "Ян ван дер Ваальс",
                vec![
                    Part::new(FirstName, "Ян"),
                    Part::new(Surname, "ван дер Ваальс"),
                ],
            ),
        ] {
            assert_eq!(morph.parse_fio(text).unwrap().parts(), expected, "{text}");
        }
    }

    #[test]
    fn van_layout_selects_the_declension_of_the_whole_name() {
        use crate::{Case, FioInput};
        use PartKind::{FirstName, Surname};

        let morph = crate::analyzer().unwrap();
        for (text, parts, genitive) in [
            (
                "Ван Аллен Джеймс",
                vec![
                    Part::new(Surname, "Ван Аллен"),
                    Part::new(FirstName, "Джеймс"),
                ],
                "Ван Аллена Джеймса",
            ),
            (
                "Джеймс Ван Аллен",
                vec![
                    Part::new(FirstName, "Джеймс"),
                    Part::new(Surname, "Ван Аллен"),
                ],
                "Джеймса Ван Аллена",
            ),
            (
                "Ван Хусен",
                vec![Part::new(Surname, "Ван Хусен")],
                "Ван Хусена",
            ),
            (
                "Ван Ян",
                vec![Part::new(Surname, "Ван"), Part::new(FirstName, "Ян")],
                "Ван Яна",
            ),
            (
                "Ван Иван",
                vec![Part::new(Surname, "Ван"), Part::new(FirstName, "Иван")],
                "Вана Ивана",
            ),
        ] {
            let fio = morph
                .parse_fio(FioInput::from(text).with_gender(Gender::Male))
                .unwrap();
            assert_eq!(fio.parts(), parts, "{text}");
            assert_eq!(fio.inflect(Case::Gent).unwrap().value, genitive);
        }
    }

    #[test]
    fn compact_initials_keep_both_roles_and_the_input_spacing() {
        use crate::{Case, FioInput};
        use PartKind::{FirstName, Patronymic, Surname};

        let morph = crate::analyzer().unwrap();
        for (text, expected, genitive) in [
            (
                "Иванов И.П.",
                vec![
                    Part::new(Surname, "Иванов"),
                    Part::new(FirstName, "И."),
                    Part::new(Patronymic, "П."),
                ],
                "Иванова И.П.",
            ),
            (
                "И.П. Иванов",
                vec![
                    Part::new(FirstName, "И."),
                    Part::new(Patronymic, "П."),
                    Part::new(Surname, "Иванов"),
                ],
                "И.П. Иванова",
            ),
            (
                "Иванов И. П.",
                vec![
                    Part::new(Surname, "Иванов"),
                    Part::new(FirstName, "И."),
                    Part::new(Patronymic, "П."),
                ],
                "Иванова И. П.",
            ),
            (
                "И.П.",
                vec![Part::new(FirstName, "И."), Part::new(Patronymic, "П.")],
                "И.П.",
            ),
            (
                "И.П.О.",
                vec![
                    Part::new(Surname, "И."),
                    Part::new(FirstName, "П."),
                    Part::new(Patronymic, "О."),
                ],
                "И.П.О.",
            ),
            (
                "И. П.О.",
                vec![
                    Part::new(Surname, "И."),
                    Part::new(FirstName, "П."),
                    Part::new(Patronymic, "О."),
                ],
                "И. П.О.",
            ),
        ] {
            let fio = morph
                .parse_fio(FioInput::from(text).with_gender(Gender::Male))
                .unwrap();
            assert_eq!(fio.parts(), expected, "{text}");
            assert_eq!(fio.inflect(Case::Nomn).unwrap().value, text);
            assert_eq!(fio.inflect(Case::Gent).unwrap().value, genitive);
        }
        for too_many in [
            "И.П. А.С.",
            "ИП Иванов И.И.",
            "Иванов И.П.О.",
            "И.П.О.А.",
            "де И.П.О.А.",
            "А.Б.В.Г. оглы",
        ] {
            assert!(matches!(
                morph.parse_fio(too_many),
                Err(crate::Error::InvalidInput(_))
            ));
        }
    }

    #[test]
    fn detected_given_name_stays_contiguous_and_can_be_used_as_input() {
        use crate::{Case, FioInput};

        let morph = crate::analyzer().unwrap();
        let text = "Джон Смит Пол";
        let detected = morph.parse_fio(text).unwrap();
        let explicit = morph.parse_fio(FioInput::parts(detected.parts())).unwrap();
        assert_eq!(detected.parts(), explicit.parts());
        assert_eq!(explicit.inflect(Case::Nomn).unwrap().value, text);
        for case in Case::ALL {
            assert_eq!(
                detected.inflect(case).unwrap().value,
                explicit.inflect(case).unwrap().value
            );
        }
        let attested = morph.parse_fio("Арами Иванов Иван").unwrap();
        assert_eq!(
            attested.parts(),
            [
                Part::new(PartKind::Patronymic, "Арами"),
                Part::new(PartKind::Surname, "Иванов"),
                Part::new(PartKind::FirstName, "Иван")
            ]
        );
    }

    #[test]
    fn turkic_patronymics_work_without_a_surname() {
        use crate::Case;
        use PartKind::{FirstName, Patronymic, Surname};

        let morph = crate::analyzer().unwrap();
        for marker in ["оглу", "уулу", "улы", "угли", "оглы"] {
            let patronymic = format!("Гусейн {marker}");
            let text = format!("Али {patronymic}");
            let parsed = morph.parse_fio(&text).unwrap();
            assert_eq!(
                parsed.parts(),
                [
                    Part::new(FirstName, "Али"),
                    Part::new(Patronymic, &patronymic)
                ],
                "{text}"
            );
            assert_eq!(parsed.gender(), Gender::Male);
            assert_eq!(parsed.inflect(Case::Gent).unwrap().value, text);
        }
        for text in ["АЛИ ГУСЕЙН ОГЛУ", "али гусейн оглу", "Али Гусейн Оглу"]
        {
            let fio = morph.parse_fio(text).unwrap();
            assert_eq!(fio.parts()[1].kind, Patronymic);
            assert_eq!(fio.inflect(Case::Gent).unwrap().value, text);
        }
        assert!(matches!(
            morph.parse_fio("Али оглы Рашид кызы"),
            Err(crate::Error::InvalidInput(_))
        ));
        let surname = morph.parse_fio("Мария Оглу").unwrap();
        assert_eq!(
            surname.parts(),
            [Part::new(FirstName, "Мария"), Part::new(Surname, "Оглу")]
        );
    }

    #[test]
    fn attested_surnames_are_recognized_in_both_orders() {
        use PartKind::{FirstName, Surname};

        let morph = crate::analyzer().unwrap();
        for (given, surname) in [
            ("Хорст", "Пройскер"),
            ("Курт", "Мюллер-Райцнер"),
            ("Маадыр-оол", "Бучукай"),
            ("Байыр-оол", "Хумбун"),
            ("Биче-оол", "Янчат"),
        ] {
            for (text, roles) in [
                (format!("{given} {surname}"), [FirstName, Surname]),
                (format!("{surname} {given}"), [Surname, FirstName]),
            ] {
                let result = morph.inflect_fio(&text).unwrap();
                let actual: Vec<_> = result.parts.iter().map(|part| part.kind).collect();
                assert_eq!(actual, roles, "{text}");
                assert!(
                    !result
                        .forms
                        .nominative
                        .notices
                        .iter()
                        .any(|notice| notice.kind == crate::NoticeKind::LayoutGuessed
                            && notice.fragment == surname),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn hyphenated_names_and_surnames_keep_their_roles() {
        use PartKind::{FirstName, Patronymic, Surname};

        let morph = crate::analyzer().unwrap();
        for (surname, name, patronymic) in [
            ("Метке", "Адыг-оол", "Николаевич"),
            ("Люндуп", "Кызыл-оол", "Климович"),
            ("Шивит-Доржу", "Кудерек", "Менгиевич"),
        ] {
            let text = format!("{surname} {name}");
            let parts = [
                Part::new(Surname, surname),
                Part::new(FirstName, name),
                Part::new(Patronymic, patronymic),
            ];
            let short = morph.parse_fio(&text).unwrap();
            assert_eq!(short.parts(), &parts[..2], "{text}");
            let full = format!("{text} {patronymic}");
            assert_eq!(morph.parse_fio(&full).unwrap().parts(), parts, "{full}");
        }
    }

    #[test]
    fn hyphenated_homonyms_warn_when_the_chosen_role_conflicts_with_the_word_parse() {
        use crate::{Case, NoticeKind};
        use PartKind::{FirstName, Surname};

        let morph = crate::analyzer().unwrap();
        for (text, spelling, role, expect_notice) in [
            ("Иван Адар-Оол", "Адар-Оол", Surname, true),
            ("Адар-Оол Иванов", "Адар-Оол", FirstName, false),
            ("Иван Биче-оол", "Биче-оол", Surname, true),
            ("Иванов Абдул-Рахман", "Абдул-Рахман", FirstName, true),
            ("Иван Абдул-Рахман", "Абдул-Рахман", Surname, false),
        ] {
            let parsed = morph.parse_fio(text).unwrap();
            assert!(
                parsed.parts().contains(&Part::new(role, spelling)),
                "{text}"
            );
            let is_layout_notice = |notice: &crate::Notice| {
                notice.kind == NoticeKind::LayoutGuessed && notice.fragment == spelling
            };
            assert_eq!(
                parsed.notices().iter().any(is_layout_notice),
                expect_notice,
                "{text}"
            );
            for case in Case::ALL {
                let form = parsed.inflect(case).unwrap();
                assert_eq!(
                    form.notices.iter().any(is_layout_notice),
                    expect_notice,
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn surname_homonyms_remain_available_as_patronymics() {
        use PartKind::{FirstName, Patronymic};

        let morph = crate::analyzer().unwrap();
        for (name, patronymic) in [
            ("Иван", "Петрович"),
            ("Ольга", "Петровна"),
            ("Кок-Кыс", "Здововна"),
            ("Владислав", "Шаевич"),
            ("Константин", "Евтихович"),
            ("Бер", "Мовшевич"),
            ("Слава", "Пиневич"),
            ("Николай", "Прокопович"),
            ("Ежи", "Федорович"),
            ("Ежи", "Фёдорович"),
        ] {
            let text = format!("{name} {patronymic}");
            let result = morph.parse_fio(&text).unwrap();
            assert_eq!(
                result.parts(),
                [
                    Part::new(FirstName, name),
                    Part::new(Patronymic, patronymic)
                ],
                "{text}"
            );
        }
        for text in ["Ежи Федорович Иванов", "Николай Прокопович Иванов"]
        {
            let result = morph.parse_fio(text).unwrap();
            assert_eq!(result.parts()[1].kind, Patronymic, "{text}");
        }
        let parts = [
            Part::new(FirstName, "Николай"),
            Part::new(Patronymic, "Прокопович"),
        ];
        let result = morph.parse_fio(crate::FioInput::parts(&parts)).unwrap();
        assert_eq!(result.parts(), parts);
    }

    #[test]
    fn confirmed_names_and_their_surname_homonyms() {
        let morph = crate::analyzer().unwrap();
        for (text, expected) in [
            ("Номин-Дари", PartKind::FirstName),
            ("Джалсан", PartKind::FirstName),
            ("Нурэль", PartKind::FirstName),
            ("Аспар", PartKind::Surname),
            ("Тео", PartKind::Surname),
        ] {
            let fio = morph.parse_fio(text).unwrap();
            assert_eq!(fio.parts().len(), 1, "{text}");
            assert_eq!(fio.parts()[0].kind, expected, "{text}");
        }
    }

    #[test]
    fn prefers_reviewed_single_name_only_at_the_initial_tie() {
        let morph = crate::analyzer().unwrap();
        for (spelling, expected) in [
            ("Агдалия", PartKind::FirstName),
            ("Пепик", PartKind::Surname),
            ("Шойгу", PartKind::Surname),
        ] {
            let fio = morph.parse_fio(spelling).unwrap();
            assert_eq!(fio.parts().len(), 1, "{spelling}");
            assert_eq!(fio.parts()[0].kind, expected, "{spelling}");
        }
    }

    #[test]
    fn roles_and_forms_survive_every_permutation() {
        let m = crate::analyzer::test_support::dictionary();
        let parts = [
            (
                PartKind::Surname,
                [
                    "Иванов",
                    "Иванова",
                    "Иванову",
                    "Иванова",
                    "Ивановым",
                    "Иванове",
                ],
            ),
            (
                PartKind::FirstName,
                ["Иван", "Ивана", "Ивану", "Ивана", "Иваном", "Иване"],
            ),
            (
                PartKind::Patronymic,
                [
                    "Иванович",
                    "Ивановича",
                    "Ивановичу",
                    "Ивановича",
                    "Ивановичем",
                    "Ивановиче",
                ],
            ),
        ];
        let orders: &[&[usize]] = &[
            &[0, 1, 2],
            &[0, 2, 1],
            &[1, 0, 2],
            &[1, 2, 0],
            &[2, 0, 1],
            &[2, 1, 0],
            &[0, 1],
            &[1, 0],
            &[0, 2],
            &[2, 0],
            &[1, 2],
            &[2, 1],
        ];
        for order in orders {
            let explicit_parts: Vec<_> = order
                .iter()
                .map(|&index| Part::new(parts[index].0, parts[index].1[0]))
                .collect();
            let text = explicit_parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let automatic = Fio::parse(m, &text, Gender::Unknown).unwrap();
            assert_eq!(automatic.parts(), explicit_parts, "{text}");
            let explicit = Fio::from_parts(m, &explicit_parts, Gender::Unknown).unwrap();
            let auto_forms = automatic.all_cases(m).unwrap();
            let explicit_forms = explicit.all_cases(m).unwrap();
            for (case_index, (auto, explicit)) in auto_forms.iter().zip(explicit_forms).enumerate()
            {
                let expected = order
                    .iter()
                    .map(|&index| parts[index].1[case_index])
                    .collect::<Vec<_>>()
                    .join(" ");
                assert_eq!(auto.value, expected, "{text}");
                assert_eq!(explicit.value, expected, "{text}");
            }
        }
    }
}
