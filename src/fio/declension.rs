//! Выбор падежной формы ФИО и подготовка уведомлений.

use std::cell::Cell;
use std::sync::OnceLock;

use super::parse_cache::ParseCache;
use super::petrovich;
use super::rule_table::{Position, RuleTable};
use super::text::{is_initials, is_vowel, keep_user_ye, restore_case};
use super::{
    DeclensionModel, Fio, FioForm, Gender, Notice, NoticeKind, PartKind, ends_with_any,
    inflected_as, is_turkic_patronymic, overrides,
};
use crate::limits::LimitError;
use crate::rules;
use crate::{Analyzer, Case, Grammeme, Parse};

impl Fio {
    fn inflected_cached(&self, morph: &ParseCache<'_>, case: Case) -> FioForm {
        let cached = self
            .unknown_gender_forms
            .get()
            .and_then(|forms| forms.get(case.index()));
        let words = cached.map_or_else(
            || self.inflect_parts(morph, case, self.gender, None),
            |forms| forms.as_unknown_gender.clone(),
        );
        self.with_fio_notices(words, |gender| match cached {
            Some(forms) => forms.as_gender(gender).to_string(),
            None => self.inflect_parts(morph, case, gender, None).value,
        })
    }

    pub(super) fn inflect_parts(
        &self,
        morph: &ParseCache<'_>,
        case: Case,
        gender: Gender,
        watch: Option<&MaleReadingWatch>,
    ) -> FioForm {
        let forms = (0..self.parts.len())
            .map(|index| self.inflect_part_at(morph, index, case, gender, watch));
        FioForm::join(forms, |index| self.separator_before(index))
    }

    fn with_fio_notices(&self, words: FioForm, inflect_as: impl Fn(Gender) -> String) -> FioForm {
        let gender_notice = self
            .unknown_gender_forms
            .get()
            .filter(|forms| {
                forms
                    .iter()
                    .any(super::UnknownGenderForms::is_gender_significant)
            })
            .map(|_| Notice::new(NoticeKind::GenderUnknown, self.text()));
        if self.notices.is_empty() && gender_notice.is_none() {
            return words;
        }
        let mut inflected = FioForm::new(words.value);
        for mut notice in self.notices.iter().cloned().chain(gender_notice) {
            let mut add_alternative = |gender| {
                let alternative = inflect_as(gender);
                if alternative != inflected.value && !notice.alternatives.contains(&alternative) {
                    notice.alternatives.push(alternative);
                }
            };
            match notice.kind {
                NoticeKind::GenderUnknown => {
                    add_alternative(Gender::Male);
                    add_alternative(Gender::Female);
                }
                NoticeKind::GenderHintConflict | NoticeKind::GenderMismatch => {
                    if let Some(gender) = self.conflicting_attested_gender() {
                        add_alternative(gender);
                    }
                }
                _ => {}
            }
            inflected.push_notice(notice);
        }
        inflected.push_notices(words.notices);
        inflected
    }

    fn inflect_part_at(
        &self,
        morph: &ParseCache<'_>,
        part_index: usize,
        case: Case,
        gender: Gender,
        watch: Option<&MaleReadingWatch>,
    ) -> FioForm {
        let part = &self.parts[part_index];
        if self.declension == DeclensionModel::EastAsian {
            let is_last = part_index + 1 == self.parts.len();
            if !is_last || gender == Gender::Female {
                return FioForm::new(part.text.clone());
            }
            // В мужском восточноазиатском имени склоняется только последнее слово.
            let (prefix, last) = part.text.rsplit_once(' ').unwrap_or(("", &part.text));
            let inflected =
                inflect_part(morph, PartKind::FirstName, last, Gender::Male, case, watch);
            return if prefix.is_empty() {
                inflected
            } else {
                inflected.map_value(|word| format!("{prefix} {word}"))
            };
        }
        let kind = if self.declension == DeclensionModel::DetectedParts
            && part.kind == PartKind::Patronymic
        {
            inflected_as(part.kind, &part.text.to_lowercase())
        } else {
            part.kind
        };
        inflect_part(morph, kind, &part.text, gender, case, watch)
    }

    pub(crate) fn inflect(&self, morph: &Analyzer, case: Case) -> Result<FioForm, LimitError> {
        crate::limits::Limits::default().run(|| {
            let morph = &ParseCache::new(morph);
            self.prepare_unknown_forms(morph);
            self.inflected_cached(morph, case)
        })
    }

    /// Возвращает формы ФИО в порядке [`Case::ALL`].
    pub fn all_cases(&self, morph: &Analyzer) -> Result<[FioForm; 6], LimitError> {
        crate::limits::Limits::default().run(|| {
            let morph = &ParseCache::new(morph);
            self.prepare_unknown_forms(morph);
            Case::ALL.map(|case| self.inflected_cached(morph, case))
        })
    }
}

fn fallback() -> &'static RuleTable {
    static TABLE: OnceLock<RuleTable> = OnceLock::new();
    TABLE.get_or_init(|| RuleTable::parse(rules::FIO_FALLBACK))
}

fn inflect_part(
    morph: &ParseCache<'_>,
    kind: PartKind,
    text: &str,
    gender: Gender,
    case: Case,
    watch: Option<&MaleReadingWatch>,
) -> FioForm {
    if case == Case::Nomn {
        return FioForm::new(text.to_string());
    }

    if kind == PartKind::Patronymic && is_turkic_patronymic(&text.to_lowercase()) {
        return FioForm::new(text.to_string());
    }

    if kind == PartKind::FirstName && text.contains(' ') {
        let forms = text
            .split_whitespace()
            .map(|word| inflect_part(morph, kind, word, gender, case, watch));
        return FioForm::join(forms, |_| " ");
    }

    if let Some((particles, last)) = text.rsplit_once(' ') {
        return inflect_part(morph, kind, last, gender, case, watch)
            .map_value(|word| format!("{particles} {word}"));
    }
    let lower = text.to_lowercase();
    let inflected = inflect_lowercase_word(morph, kind, &lower, gender, case, watch)
        .unwrap_or_else(|| {
            if is_initials(&lower) {
                FioForm::new(lower.clone())
            } else {
                unchanged(&lower)
            }
        });
    let mut result = FioForm::new(if inflected.value == lower {
        text.to_owned()
    } else {
        restore_case(text, &inflected.value)
    });
    result.push_notices(inflected.notices.into_iter().map(|notice| Notice {
        fragment: text.to_string(),
        ..notice
    }));
    result
}

fn inflect_lowercase_word(
    morph: &ParseCache<'_>,
    kind: PartKind,
    lower: &str,
    gender: Gender,
    case: Case,
    watch: Option<&MaleReadingWatch>,
) -> Option<FioForm> {
    let result = select_word_form(morph, kind, lower, gender, case, watch)?;
    Some(result.map_value(|form| keep_user_ye(lower, form)))
}

fn unchanged(lower: &str) -> FioForm {
    let mut unchanged = FioForm::new(lower.to_string());
    unchanged.push_notice(Notice::new(NoticeKind::WordUnchanged, lower));
    unchanged
}

fn guessed_by_ending(lower: &str, form: String) -> FioForm {
    let mut guessed = FioForm::new(form);
    guessed.push_notice(Notice::new(NoticeKind::HeuristicEnding, lower));
    guessed
}

fn select_word_form(
    morph: &ParseCache<'_>,
    kind: PartKind,
    lower: &str,
    gender: Gender,
    case: Case,
    watch: Option<&MaleReadingWatch>,
) -> Option<FioForm> {
    let rules_gender = if gender == Gender::Unknown {
        Gender::Male
    } else {
        gender
    };
    if let Some(form) = overrides().inflect(kind, lower, rules_gender, case, Position::Single) {
        return Some(FioForm::new(form));
    }
    // До поиска в словаре проверяем исключения "Петровича" по точному написанию.
    if let Some(form) = petrovich::inflect_exact(kind, lower, rules_gender, case) {
        return Some(FioForm::new(form));
    }
    let marker = match kind {
        PartKind::Surname => Grammeme::Surn,
        PartKind::FirstName => Grammeme::Name,
        PartKind::Patronymic => Grammeme::Patr,
    };
    let is_compound = lower.contains('-');
    // Словарная форма целого слова имеет приоритет перед склонением частей по дефису.
    if let Some(form) = dict_inflect(morph, lower, marker, gender, case, watch) {
        return Some(FioForm::new(form));
    }
    if let Some((first, rest)) = lower.split_once('-')
        && let Some(first) =
            overrides().inflect(kind, first, rules_gender, case, Position::FirstOfCompound)
    {
        let rest = inflect_lowercase_word(morph, kind, rest, gender, case, watch)?;
        return Some(rest.map_value(|rest| format!("{first}-{rest}")));
    }
    if lower.chars().count() == 1 && lower.chars().all(char::is_alphabetic) {
        return Some(FioForm::new(lower.to_string()));
    }
    if !is_compound
        && rules_gender == Gender::Male
        && kind != PartKind::FirstName
        && let Some(form) = inflect_special_ending(lower, case)
    {
        return Some(guessed_by_ending(lower, form));
    }
    if let Some(form) = petrovich::inflect(kind, lower, rules_gender, case) {
        return Some(FioForm::new(form));
    }
    if is_compound {
        return Some(inflect_compound(morph, kind, lower, gender, case, watch));
    }
    let form = match kind {
        PartKind::Surname | PartKind::FirstName => {
            fallback().inflect(kind, lower, rules_gender, case, Position::Single)
        }
        PartKind::Patronymic if is_turkic_patronymic(lower) => {
            return Some(FioForm::new(lower.to_string()));
        }
        PartKind::Patronymic => inflect_patronymic(lower, case),
    }?;
    Some(guessed_by_ending(lower, form))
}

fn inflect_compound(
    morph: &ParseCache<'_>,
    kind: PartKind,
    lower: &str,
    gender: Gender,
    case: Case,
    watch: Option<&MaleReadingWatch>,
) -> FioForm {
    let is_turkic_patronymic = kind == PartKind::Patronymic && is_turkic_patronymic(lower);
    let forms = lower.split('-').map(|piece| {
        inflect_lowercase_word(morph, kind, piece, gender, case, watch).unwrap_or_else(|| {
            if is_turkic_patronymic {
                FioForm::new(piece.to_string())
            } else {
                unchanged(piece)
            }
        })
    });
    FioForm::join(forms, |_| "-")
}

// Подбирает форму по модели слов на "-ич" или с беглой гласной перед "ц" или "к".
fn inflect_special_ending(lower: &str, case: Case) -> Option<String> {
    if let Some(stem) = lower.strip_suffix("ич")
        && stem.chars().nth(1).is_some()
    {
        let takes_om_ending = ends_with_any(lower, &["мич", "ьич", "кич"]);
        let ablt = if takes_om_ending { "ом" } else { "ем" };
        return Some(format!("{lower}{}", masculine_ending(case, ablt)));
    }
    let mut chars = lower.char_indices().rev();
    let (_, last) = chars.next()?;
    let (vowel_at, vowel) = chars.next()?;
    let (_, before) = chars.next()?;
    if chars.next().is_none()
        || !matches!((vowel, last), ('е', 'ц') | ('о' | 'е' | 'ё', 'к'))
        || is_vowel(before)
        || before == 'й'
    {
        return None;
    }
    let ending = masculine_ending(case, "ом");
    let mut stem = String::with_capacity(lower.len() + ending.len());
    stem.push_str(&lower[..vowel_at]);
    if before == 'л' {
        stem.push('ь');
    }
    stem.push(last);
    stem.push_str(ending);
    Some(stem)
}

fn masculine_ending(case: Case, ablt: &'static str) -> &'static str {
    ["", "а", "у", "а", ablt, "е"][case.index()]
}

fn inflect_patronymic(lower: &str, case: Case) -> Option<String> {
    if lower.ends_with("ович") || lower.ends_with("евич") {
        return Some(format!("{lower}{}", masculine_ending(case, "ем")));
    }
    if lower.ends_with("ич") {
        return Some(format!("{lower}{}", masculine_ending(case, "ом")));
    }
    if let Some(stem) = lower.strip_suffix("на") {
        return Some(format!(
            "{stem}н{}",
            ["а", "ы", "е", "у", "ой", "е"][case.index()]
        ));
    }
    None
}

fn dictionary_parse_index(
    parses: &[Parse],
    lower: &str,
    marker: Grammeme,
    gender: Gender,
) -> Option<usize> {
    let wanted_gender = gender.grammeme();
    // При склонении мужской фамилии на согласную пропускаем варианты,
    // в которых она разобрана как несклоняемая фамилия общего рода.
    let is_male_consonant_surname = marker == Grammeme::Surn
        && gender == Gender::Male
        && lower
            .chars()
            .last()
            .is_some_and(|c| "бвгджзйклмнпрстфхцчшщ".contains(c));
    parses.iter().position(|parse| {
        let tag = parse.tag();
        let is_common_indeclinable =
            tag.gender() == Some(Grammeme::MsF) && tag.contains(Grammeme::Fixd);
        parse.is_known()
            && tag.contains(marker)
            && tag.contains(Grammeme::Nomn)
            && tag.contains(Grammeme::Sing)
            && wanted_gender.is_none_or(|wanted| {
                tag.gender() == Some(wanted) || tag.gender() == Some(Grammeme::MsF)
            })
            && !(is_male_consonant_surname && is_common_indeclinable)
    })
}

#[derive(Default)]
pub(super) struct MaleReadingWatch {
    pub(super) is_male_reading_different: Cell<bool>,
}

fn dict_inflect(
    morph: &ParseCache<'_>,
    lower: &str,
    marker: Grammeme,
    gender: Gender,
    case: Case,
    watch: Option<&MaleReadingWatch>,
) -> Option<String> {
    let parses = morph.parse(lower);
    let parse_index = dictionary_parse_index(&parses, lower, marker, gender);
    if let Some(watch) = watch
        && gender == Gender::Unknown
        && parse_index != dictionary_parse_index(&parses, lower, marker, Gender::Male)
    {
        watch.is_male_reading_different.set(true);
    }
    let form = parses[parse_index?]
        .inflect_set_raw([case.grammeme(), Grammeme::Sing].into_iter().collect())?;
    Some(form.word().to_string())
}
