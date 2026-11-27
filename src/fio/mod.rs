//! Разбор и склонение ФИО.

mod declension;
mod gender;
mod notice;
mod parse_cache;
mod petrovich;
mod recognition;
mod rule_table;
mod text;
mod validation;

use std::fmt;
use std::sync::OnceLock;

use crate::dict::NameKind;
use crate::rules;
use crate::{Analyzer, Case, Grammeme};

use declension::MaleReadingWatch;
use gender::{attested_genders, detect_gender};
pub use notice::{FioForm, Notice, NoticeKind};
use parse_cache::ParseCache;
use rule_table::RuleTable;

/// Максимальная длина ФИО в символах (`char`), включая разделители.
pub const MAX_FIO_CHARS: usize = 300;

/// Пол для склонения ФИО. Может быть задан явно, определен анализатором или остаться неизвестным.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gender {
    /// Мужской
    Male,
    /// Женский
    Female,
    /// Не определен
    Unknown,
}

impl Gender {
    pub(crate) fn grammeme(self) -> Option<Grammeme> {
        match self {
            Gender::Male => Some(Grammeme::Masc),
            Gender::Female => Some(Grammeme::Femn),
            Gender::Unknown => None,
        }
    }

    /// Возвращает `"male"`, `"female"` или `"unknown"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Gender::Male => "male",
            Gender::Female => "female",
            Gender::Unknown => "unknown",
        }
    }
}

impl fmt::Display for Gender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Ошибки разбора ФИО.
#[derive(Debug)]
pub enum Error {
    /// Пустой ввод
    Empty,
    /// Превышено число частей или их общая длина.
    PartsTooLarge,
    /// ФИО не удалось разобрать, например из-за недопустимых символов.
    Fio(String),
    /// Анализ остановлен из-за превышения лимита.
    Limit(crate::limits::LimitError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Empty => f.write_str("пустая строка"),
            Error::PartsTooLarge => write!(
                f,
                "ФИО должно содержать не более трех частей и {MAX_FIO_CHARS} символов"
            ),
            Error::Fio(text) => write!(f, "не удалось разобрать ФИО: {text}"),
            Error::Limit(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Limit(error) => Some(error),
            _ => None,
        }
    }
}

/// Роль части ФИО.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartKind {
    /// Фамилия
    Surname,
    /// Имя
    FirstName,
    /// Отчество
    Patronymic,
}

impl PartKind {
    fn name_kind(self) -> NameKind {
        match self {
            PartKind::Surname => NameKind::Surname,
            PartKind::FirstName => NameKind::FirstName,
            PartKind::Patronymic => NameKind::Patronymic,
        }
    }
}

/// Имя, фамилия или отчество в именительном падеже.
///
/// [`FioParse::parts`](crate::FioParse::parts) возвращает части, которые распознал анализатор.
/// Если роли частей уже известны, передайте их через [`FioInput::parts`](crate::FioInput::parts).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part {
    /// Роль части ФИО
    pub kind: PartKind,
    /// Написание в именительном падеже, например `"Мария"`
    pub text: String,
}

impl Part {
    /// Создает часть ФИО с указанной ролью и написанием в именительном падеже.
    pub fn new(kind: PartKind, text: impl Into<String>) -> Part {
        Part {
            kind,
            text: text.into(),
        }
    }
}

/// ФИО, подготовленное к склонению.
#[derive(Debug)]
pub struct Fio {
    parts: Vec<Part>,
    gender: Gender,
    notices: Vec<Notice>,
    unknown_gender_forms: OnceLock<Box<[UnknownGenderForms; 6]>>,
    // По этим данным проверяем, согласуются ли части ФИО друг с другом и с указанным полом.
    attested_genders: Vec<Gender>,
    declension: DeclensionModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclensionModel {
    // Пользователь указал роль каждой части.
    Parts,
    // Анализатор определил роли частей.
    DetectedParts,
    // Границы последовательности инициалов без пробелов.
    CompactInitials { first: usize, last: usize },
    // В составном восточноазиатском имени склоняем только последнее слово.
    // Для женщины сохраняем имя целиком в исходной форме.
    EastAsian,
}

#[derive(Debug)]
struct UnknownGenderForms {
    as_unknown_gender: FioForm,
    as_male: String,
    as_female: String,
}

impl UnknownGenderForms {
    fn as_gender(&self, gender: Gender) -> &str {
        match gender {
            Gender::Male => &self.as_male,
            Gender::Female => &self.as_female,
            Gender::Unknown => &self.as_unknown_gender.value,
        }
    }

    fn is_gender_significant(&self) -> bool {
        self.as_unknown_gender.value != self.as_male
            || self.as_unknown_gender.value != self.as_female
    }
}

const TURKIC_SON_WORDS: [&str; 5] = ["оглы", "оглу", "угли", "улы", "уулу"];

const TURKIC_DAUGHTER_WORDS: [&str; 3] = ["кызы", "гызы", "кизи"];

fn turkic_patronymic_gender(lower: &str) -> Option<Gender> {
    // Учитываем слитное написание "оглы" и "кызы" с именем отца.
    if lower.ends_with("оглы") {
        return Some(Gender::Male);
    }
    if lower.ends_with("кызы") {
        return Some(Gender::Female);
    }
    let (_, last) = lower.rsplit_once(' ')?;
    if TURKIC_SON_WORDS.contains(&last) {
        Some(Gender::Male)
    } else if TURKIC_DAUGHTER_WORDS.contains(&last) {
        Some(Gender::Female)
    } else {
        None
    }
}

fn is_turkic_patronymic(lower: &str) -> bool {
    turkic_patronymic_gender(lower).is_some()
}

fn is_patronymic_like(lower: &str) -> bool {
    (lower.chars().count() > 4 && ends_with_any(lower, &["ич", "овна", "евна", "ична"]))
        || is_turkic_patronymic(lower)
}

// Часть на месте отчества склоняем как имя, если в ней нет признаков отчества.
fn inflected_as(kind: PartKind, lower: &str) -> PartKind {
    if kind == PartKind::Patronymic && !is_patronymic_like(lower) {
        PartKind::FirstName
    } else {
        kind
    }
}

fn overrides() -> &'static RuleTable {
    static TABLE: OnceLock<RuleTable> = OnceLock::new();
    TABLE.get_or_init(|| RuleTable::parse(rules::FIO_OVERRIDES))
}

fn find_part(parts: &[Part], kind: PartKind) -> Option<&Part> {
    parts.iter().find(|part| part.kind == kind)
}

fn ends_with_any(word: &str, endings: &[&str]) -> bool {
    endings.iter().any(|ending| word.ends_with(ending))
}

impl Fio {
    /// Готовит к склонению ФИО из заданных частей, сохраняя их порядок.
    /// При [`Gender::Unknown`] пытается определить пол по ФИО.
    ///
    /// Передайте от одной до трех частей в именительном падеже. Каждую роль можно указать один раз.
    /// Имя может состоять из нескольких слов, а фамилия - включать частицы, как в "де Голль".
    /// Пробелы по краям удаляются, между словами остается один пробел.
    /// Каждая часть склоняется по своей роли. Составные восточноазиатские имена
    /// автоматически распознает [`Fio::parse`].
    ///
    /// # Ошибки
    ///
    /// - [`Error::Empty`], если список пуст или одна из частей пуста либо состоит из пробелов.
    /// - [`Error::Fio`], если роли повторяются или в записи есть недопустимые символы.
    /// - [`Error::PartsTooLarge`], если частей больше трех или общая длина превышает 300 символов.
    /// - [`Error::Limit`], если превышен лимит анализа.
    pub fn from_parts(morph: &Analyzer, parts: &[Part], hint: Gender) -> Result<Fio, Error> {
        crate::limits::Limits::default()
            .run(|| {
                let parts = validation::validate_parts(parts)?;
                Ok(Fio::from_parts_cached(
                    &ParseCache::new(morph),
                    parts,
                    DeclensionModel::Parts,
                    hint,
                ))
            })
            .map_err(Error::Limit)?
    }

    /// Возвращает части в исходном порядке, без пробелов по краям и с одним пробелом между словами.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    pub(crate) fn into_parts(self) -> Vec<Part> {
        self.parts
    }

    /// Возвращает определенный или явно заданный пол.
    pub fn gender(&self) -> Gender {
        self.gender
    }

    /// Возвращает уведомления о распознавании ФИО, общие для всех падежей.
    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    fn from_parts_cached(
        morph: &ParseCache<'_>,
        parts: Vec<Part>,
        declension: DeclensionModel,
        hint: Gender,
    ) -> Fio {
        let (gender, attested_genders) = if declension == DeclensionModel::EastAsian {
            (hint, Vec::new())
        } else {
            let gender = if hint == Gender::Unknown {
                detect_gender(morph, &parts)
            } else {
                hint
            };
            (gender, attested_genders(morph, &parts, hint))
        };
        let mut fio = Fio {
            parts,
            gender,
            notices: Vec::new(),
            unknown_gender_forms: OnceLock::new(),
            attested_genders,
            declension,
        };
        if hint != Gender::Unknown {
            if fio.conflicting_attested_gender().is_some() {
                fio.notices
                    .push(Notice::new(NoticeKind::GenderHintConflict, fio.text()));
            }
            return fio;
        }
        if gender != Gender::Unknown && fio.attested_genders.len() > 1 {
            fio.notices
                .push(Notice::new(NoticeKind::GenderMismatch, fio.text()));
        }
        fio
    }

    fn prepare_unknown_forms(&self, morph: &ParseCache<'_>) {
        if self.gender != Gender::Unknown || self.unknown_gender_forms.get().is_some() {
            return;
        }
        let forms = Case::ALL.map(|case| {
            let watch = MaleReadingWatch::default();
            let as_unknown_gender = self.inflect_parts(morph, case, Gender::Unknown, Some(&watch));
            // При неизвестном поле уже использовали правила для мужского рода. Повторяем склонение,
            // только если указание мужского пола меняет выбор словарного разбора.
            let as_male = if watch.is_male_reading_different.get() {
                self.inflect_parts(morph, case, Gender::Male, None).value
            } else {
                as_unknown_gender.value.clone()
            };
            UnknownGenderForms {
                as_male,
                as_female: self.inflect_parts(morph, case, Gender::Female, None).value,
                as_unknown_gender,
            }
        });
        // При исчерпании лимита следующий вызов должен заново вычислить все шесть форм.
        if crate::limits::error().is_none() {
            let _ = self.unknown_gender_forms.set(Box::new(forms));
        }
    }

    fn separator_before(&self, index: usize) -> &'static str {
        match self.declension {
            _ if index == 0 => "",
            DeclensionModel::CompactInitials { first, last } if first < index && index <= last => {
                ""
            }
            _ => " ",
        }
    }

    fn text(&self) -> String {
        let mut text = String::new();
        for (index, part) in self.parts.iter().enumerate() {
            text.push_str(self.separator_before(index));
            text.push_str(&part.text);
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FioInput;
    use crate::limits::{LimitError, Limits};

    #[test]
    fn unchanged_names_keep_their_original_unicode_spelling() {
        let morph = crate::analyzer().unwrap();
        for name in ["İpek", "GROẞ"] {
            let parts = [Part::new(PartKind::FirstName, name)];
            let fio = morph
                .parse_fio(FioInput::parts(&parts).with_gender(Gender::Female))
                .unwrap();
            for case in Case::ALL.into_iter().skip(1) {
                let form = fio.inflect(case).unwrap();
                assert_eq!(form.value, name);
                assert!(
                    form.notices
                        .iter()
                        .any(|n| n.kind == NoticeKind::WordUnchanged && n.fragment == name)
                );
                assert!(morph.parse_fio(&form.value).is_ok());
            }
        }
    }

    #[test]
    fn kuzma_gender_hint_conflict_depends_on_role_and_context() {
        let morph = crate::analyzer().unwrap();
        let name = [Part::new(PartKind::FirstName, "Кузьма")];
        let surname = [Part::new(PartKind::Surname, "Кузьма")];
        let full_name = [Part::new(PartKind::Surname, "Ким"), name[0].clone()];
        for (input, conflict) in [
            (FioInput::from("КУЗЬМА"), true),
            (FioInput::parts(&name), true),
            (FioInput::parts(&surname), false),
            (FioInput::parts(&full_name), false),
            (FioInput::from("Лука"), false),
            (FioInput::from("Фома"), false),
        ] {
            let fio = morph.parse_fio(input.with_gender(Gender::Female)).unwrap();
            assert_eq!(fio.gender(), Gender::Female);
            assert_eq!(
                fio.notices()
                    .iter()
                    .any(|n| n.kind == NoticeKind::GenderHintConflict),
                conflict,
                "{:?}",
                fio.parts()
            );
        }
    }

    #[test]
    fn spaced_patronymic_oglu_determines_gender() {
        let morph = crate::analyzer().unwrap();
        let parts = [Part::new(PartKind::Patronymic, "Гусейн оглу")];
        let explicit = morph.parse_fio(crate::FioInput::parts(&parts)).unwrap();
        assert_eq!(explicit.gender(), Gender::Male);
        assert_eq!(explicit.inflect(Case::Gent).unwrap().value, "Гусейн оглу");

        let detected = morph.parse_fio("Шевченко Саша Гусейн оглу").unwrap();
        assert_eq!(detected.gender(), Gender::Male);
        assert_eq!(detected.parts().last(), parts.first());
    }

    #[test]
    fn failed_declension_does_not_cache_partial_forms() {
        let morph = crate::analyzer::analyzer().unwrap();
        for (name, gender) in [
            ("Вячеслав Тихонов", Gender::Male),
            ("Женя Бондарчук", Gender::Unknown),
        ] {
            let fio = Fio::parse(&morph, name, Gender::Unknown).unwrap();
            assert_eq!(fio.gender(), gender);
            assert!(fio.unknown_gender_forms.get().is_none());
            let result = Limits {
                max_results: 1,
                ..Limits::default()
            }
            .run(|| {
                assert!(fio.inflect(&morph, Case::Gent).is_err());
            });
            assert_eq!(result, Err(LimitError::ResultLimitExceeded));
            assert!(fio.unknown_gender_forms.get().is_none());
            let form = fio.inflect(&morph, Case::Gent).unwrap();
            assert_eq!(
                fio.unknown_gender_forms.get().is_some(),
                gender == Gender::Unknown
            );
            assert_eq!(form, fio.all_cases(&morph).unwrap()[Case::Gent.index()]);
            let reports_unknown_gender = form
                .notices
                .iter()
                .any(|notice| notice.kind == NoticeKind::GenderUnknown);
            assert_eq!(reports_unknown_gender, gender == Gender::Unknown);
        }
    }
}
