//! Определение пола по ФИО и учет пола, заданного пользователем.

use super::parse_cache::ParseCache;
use super::petrovich;
use super::text::{is_initials, last_word};
use super::{
    Fio, Gender, Part, PartKind, ends_with_any, find_part, is_patronymic_like, overrides,
    turkic_patronymic_gender,
};
use crate::dict::{NameGender, NameKind};
use crate::{Analyzer, Grammeme};

impl Fio {
    pub(super) fn conflicting_attested_gender(&self) -> Option<Gender> {
        if self.gender == Gender::Unknown {
            return None;
        }
        self.attested_genders
            .iter()
            .copied()
            .find(|attested| *attested != self.gender)
    }
}

fn patronymic_gender(lower: &str) -> Gender {
    if lower.ends_with("ич") {
        Gender::Male
    } else if lower.ends_with("на") {
        Gender::Female
    } else {
        turkic_patronymic_gender(lower)
            .unwrap_or_else(|| petrovich::gender(PartKind::Patronymic, last_word(lower, &[' '])))
    }
}

const POSSESSIVE_FEMALE_ENDINGS: [&str; 7] = ["ова", "ева", "ёва", "ина", "ына", "ская", "цкая"];

const POSSESSIVE_MALE_ENDINGS: [&str; 7] = ["ов", "ев", "ёв", "ин", "ын", "ский", "цкий"];

pub(super) fn part_gender(morph: &ParseCache<'_>, kind: PartKind, lower: &str) -> Gender {
    let base = last_word(lower, &[' ']);
    // По инициалам пол определить нельзя.
    if is_initials(base) {
        return Gender::Unknown;
    }
    if let Some(gender) = overrides().gender(kind, base) {
        return gender;
    }
    if kind == PartKind::Patronymic {
        // Составное отчество вроде "Гусейн оглу" проверяем целиком.
        return patronymic_gender(lower);
    }
    if kind == PartKind::Surname {
        return surname_grammatical_gender(morph, base);
    }
    // Для имен из списка "Петровича", общих для мужчин и женщин, пол оставляем неопределенным.
    if petrovich::is_androgynous(kind, base) {
        return Gender::Unknown;
    }
    if let Some(info) = morph.names().lookup_normalized_raw(kind.name_kind(), base) {
        match info.gender {
            NameGender::Male => return Gender::Male,
            NameGender::Female => return Gender::Female,
            NameGender::Both => return Gender::Unknown,
            NameGender::Unknown => {}
        }
    }
    let dictionary_gender = dict_gender(morph, base, Grammeme::Name);
    if dictionary_gender != Gender::Unknown {
        return dictionary_gender;
    }
    let rules_gender = petrovich::gender(kind, base);
    if rules_gender != Gender::Unknown {
        return rules_gender;
    }
    name_suffix_gender(base)
}

// Сначала проверяем исключения. Если исключения нет, а в базе имен для фамилии
// указано значение Both, оставляем пол неопределенным.
fn surname_grammatical_gender(morph: &ParseCache<'_>, lower: &str) -> Gender {
    let base = last_word(lower, &[' ', '-']);
    if let Some(gender) = overrides().gender(PartKind::Surname, base) {
        return gender;
    }
    let entry = morph.names().lookup_normalized_raw(NameKind::Surname, base);
    if entry.is_some_and(|info| info.gender == NameGender::Both) {
        return Gender::Unknown;
    }
    let possessive = possessive_surname_gender(base);
    if possessive != Gender::Unknown {
        return if is_ending_gender_disputed(morph, base, possessive) {
            Gender::Unknown
        } else {
            possessive
        };
    }
    let adjective = surname_gender_by_ending(base);
    let Some(grammeme) = adjective.grammeme() else {
        return Gender::Unknown;
    };

    let is_adjective_paradigm = morph.parse(base).iter().any(|parse| {
        let tag = parse.tag();
        parse.is_known()
            && (tag.contains(Grammeme::Surn) || (entry.is_some() && tag.contains(Grammeme::Adjf)))
            && tag.contains(Grammeme::Nomn)
            && tag.contains(Grammeme::Sing)
            && tag.contains(grammeme)
            && parse
                .inflect_set_raw([Grammeme::Gent, Grammeme::Sing].into_iter().collect())
                .is_some_and(|form| match adjective {
                    Gender::Male => ends_with_any(form.word(), &["ого", "его"]),
                    Gender::Female => ends_with_any(form.word(), &["ой", "ей"]),
                    Gender::Unknown => false,
                })
    });
    if is_adjective_paradigm {
        return adjective;
    }
    // Для редкой фамилии на -ая проверяем женское написание и его мужскую пару.
    if entry.is_some_and(|info| info.gender == NameGender::Female)
        && let Some(stem) = base.strip_suffix("ая")
        && ["ый", "ий", "ой"].iter().any(|ending| {
            morph
                .names()
                .lookup_normalized_raw(NameKind::Surname, &format!("{stem}{ending}"))
                .is_some_and(|info| info.gender == NameGender::Male)
        })
    {
        return Gender::Female;
    }
    Gender::Unknown
}

// Класс 2 соответствует частотному весу от 100 до 999.
const FREQUENT_NAME_CLASS: u8 = 2;

pub(super) fn frequent_name_gender(morph: &Analyzer, lower: &str) -> Option<NameGender> {
    morph
        .names()
        .lookup_normalized_raw(NameKind::FirstName, lower)
        .filter(|info| info.frequency_class >= FREQUENT_NAME_CLASS)
        .map(|info| info.gender)
}

fn is_frequent_name(morph: &Analyzer, lower: &str) -> bool {
    matches!(
        frequent_name_gender(morph, lower),
        Some(NameGender::Male | NameGender::Female)
    )
}

// Сначала определяем пол по отчеству, затем по имени. При расхождении имени
// и фамилии выбираем фамилию, если окончание подтверждает ее род, а имя не входит
// в список распространенных мужских или женских имен.
pub(super) fn detect_gender(morph: &ParseCache<'_>, parts: &[Part]) -> Gender {
    let gender_of = |kind: PartKind| match find_part(parts, kind) {
        Some(part) => part_gender(morph, kind, &part.text.to_lowercase()),
        None => Gender::Unknown,
    };
    let patronymic = gender_of(PartKind::Patronymic);
    if patronymic != Gender::Unknown {
        return patronymic;
    }
    let name = gender_of(PartKind::FirstName);
    let surname = gender_of(PartKind::Surname);
    let surname_by_ending = match find_part(parts, PartKind::Surname) {
        Some(part) => surname_gender_by_ending(&part.text.to_lowercase()),
        None => Gender::Unknown,
    };
    let is_name_frequent = find_part(parts, PartKind::FirstName)
        .is_some_and(|part| is_frequent_name(morph, &part.text.to_lowercase()));
    let is_surname_decisive = surname != Gender::Unknown
        && surname != name
        && surname_by_ending == surname
        && !is_name_frequent;
    if name == Gender::Unknown || is_surname_decisive {
        surname
    } else {
        name
    }
}

pub(super) fn attested_genders(
    morph: &ParseCache<'_>,
    parts: &[Part],
    hint: Gender,
) -> Vec<Gender> {
    let lower_of = |kind: PartKind| find_part(parts, kind).map(|part| part.text.to_lowercase());
    let patronymic_gender = match lower_of(PartKind::Patronymic) {
        Some(patronymic) if is_patronymic_like(&patronymic) => patronymic_gender(&patronymic),
        _ => Gender::Unknown,
    };
    let name_gender = match lower_of(PartKind::FirstName) {
        Some(name)
            if is_frequent_name(morph, &name)
                || (hint == Gender::Female && parts.len() == 1 && name == "кузьма") =>
        {
            part_gender(morph, PartKind::FirstName, &name)
        }
        _ => Gender::Unknown,
    };
    let surname_gender = match find_part(parts, PartKind::Surname) {
        Some(surname) => surname_grammatical_gender(morph, &surname.text.to_lowercase()),
        None => Gender::Unknown,
    };
    let mut genders: Vec<Gender> = Vec::new();
    for gender in [patronymic_gender, name_gender, surname_gender] {
        if gender != Gender::Unknown && !genders.contains(&gender) {
            genders.push(gender);
        }
    }
    genders
}

// Ищет словарный разбор существительного, который ставит под сомнение
// род, определенный по окончанию фамилии.
fn is_ending_gender_disputed(morph: &ParseCache<'_>, surname: &str, gender: Gender) -> bool {
    let base = last_word(surname, &[' ', '-']);
    let Some(gender_grammeme) = gender.grammeme() else {
        return false;
    };
    morph.parse(base).iter().any(|parse| {
        let tag = parse.tag();
        parse.is_known()
            && tag.pos() == Some(Grammeme::Noun)
            && is_nomn(tag)
            && tag.grammatical_number() != Some(Grammeme::Plur)
            && ((!tag.contains(Grammeme::Surn) && !tag.contains(Grammeme::Geox))
                || !tag.contains(gender_grammeme))
    })
}

pub(super) fn possessive_surname_gender(lower: &str) -> Gender {
    let base = last_word(lower, &[' ', '-']);
    if ends_with_any(base, &POSSESSIVE_FEMALE_ENDINGS) {
        Gender::Female
    } else if ends_with_any(base, &POSSESSIVE_MALE_ENDINGS) {
        Gender::Male
    } else {
        Gender::Unknown
    }
}

// Учитывает словарные разборы в именительном падеже единственного числа.
fn dict_gender(morph: &ParseCache<'_>, lower: &str, marker: Grammeme) -> Gender {
    let first = lower.split('-').next().unwrap_or(lower);
    let mut has_masculine = false;
    let mut has_feminine = false;
    for parse in morph.parse(first).iter() {
        let tag = parse.tag();
        if parse.is_known()
            && tag.contains(marker)
            && tag.contains(Grammeme::Nomn)
            && tag.contains(Grammeme::Sing)
        {
            match tag.gender() {
                Some(Grammeme::Masc) => has_masculine = true,
                Some(Grammeme::Femn) => has_feminine = true,
                _ => {}
            }
        }
    }
    match (has_masculine, has_feminine) {
        (true, false) => Gender::Male,
        (false, true) => Gender::Female,
        _ => Gender::Unknown,
    }
}

fn name_suffix_gender(lower: &str) -> Gender {
    let first = lower.split('-').next().unwrap_or(lower);
    if first.ends_with(['а', 'я']) {
        Gender::Female
    } else if first.ends_with(['ь', 'о', 'е', 'и', 'у', 'э', 'ю']) {
        Gender::Unknown
    } else {
        Gender::Male
    }
}

fn surname_gender_by_ending(lower: &str) -> Gender {
    const ADJECTIVE_FEMALE_ENDINGS: [&str; 2] = ["ая", "яя"];
    const ADJECTIVE_MALE_ENDINGS: [&str; 3] = ["ый", "ой", "ий"];
    let base = last_word(lower, &[' ', '-']);
    match possessive_surname_gender(base) {
        Gender::Unknown if ends_with_any(base, &ADJECTIVE_FEMALE_ENDINGS) => Gender::Female,
        Gender::Unknown if ends_with_any(base, &ADJECTIVE_MALE_ENDINGS) => Gender::Male,
        gender => gender,
    }
}

fn is_nomn(tag: &crate::Tag) -> bool {
    tag.case().map(Grammeme::fix_rare_case) == Some(Grammeme::Nomn)
}
