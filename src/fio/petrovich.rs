use std::sync::OnceLock;

use super::rule_table::{Position, RuleTable};
use super::text::last_word;
use super::{Gender, PartKind};
use crate::Case;
use crate::rules;

fn table() -> &'static RuleTable {
    static TABLE: OnceLock<RuleTable> = OnceLock::new();
    TABLE.get_or_init(|| RuleTable::parse(rules::FIO_PETROVICH))
}

// Применяет первое правило, подходящее по написанию слова или его окончанию.
pub(crate) fn inflect(kind: PartKind, lower: &str, gender: Gender, case: Case) -> Option<String> {
    inflect_parts(lower, case, |part, position| {
        table().inflect(kind, part, gender, case, position)
    })
}

// Ищет правило по точному написанию. В слове с дефисами проверяет каждую часть отдельно.
pub(crate) fn inflect_exact(
    kind: PartKind,
    lower: &str,
    gender: Gender,
    case: Case,
) -> Option<String> {
    inflect_parts(lower, case, |part, position| {
        table().inflect_exact(kind, part, gender, case, position)
    })
}

fn inflect_parts(
    lower: &str,
    case: Case,
    inflect_part: impl Fn(&str, Position) -> Option<String>,
) -> Option<String> {
    if case == Case::Nomn {
        return Some(lower.to_string());
    }
    let Some((first, rest)) = lower.split_once('-') else {
        return inflect_part(lower, Position::Single);
    };
    let mut inflected = inflect_part(first, Position::FirstOfCompound)?;
    for part in rest.split('-') {
        let next = inflect_part(part, Position::LaterOfCompound)?;
        inflected.push('-');
        inflected.push_str(&next);
    }
    Some(inflected)
}

pub(crate) fn gender(kind: PartKind, lower: &str) -> Gender {
    table()
        .gender(kind, last_word(lower, &['-']))
        .unwrap_or(Gender::Unknown)
}

pub(crate) fn is_androgynous(kind: PartKind, lower: &str) -> bool {
    table().is_listed_androgynous(kind, lower)
}
