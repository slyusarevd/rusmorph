use super::{Gender, PartKind};
use crate::Case;
use crate::rules::RulesFile;

const HEADER: [&str; 9] = [
    "часть",
    "пол",
    "шаблон",
    "рд",
    "дт",
    "вн",
    "тв",
    "пр",
    "метки",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Position {
    Single,
    FirstOfCompound,
    LaterOfCompound,
}

struct Rule {
    part: Option<PartKind>,
    // Звездочка в графе пола означает, что правило склонения подходит для любого пола.
    gender: Option<Gender>,
    pattern: &'static str,
    is_whole_word: bool,
    // Правки для пяти косвенных падежей берем из таблицы. В именительном
    // сохраняем исходное слово. `None` означает, что правило определяет пол.
    case_modifiers: Option<[&'static str; 6]>,
    is_first_part_only: bool,
}

impl Rule {
    fn parse(file: RulesFile, line: usize, cols: &[&'static str]) -> Self {
        let invalid = |what: &str| -> ! { file.panic_at(line, &format!("{what}: {cols:?}")) };
        let part = match cols[0] {
            "фамилия" => Some(PartKind::Surname),
            "имя" => Some(PartKind::FirstName),
            "отчество" => Some(PartKind::Patronymic),
            "*" => None,
            _ => invalid("часть: фамилия, имя, отчество или *"),
        };
        let gender = match cols[1] {
            "м" => Some(Gender::Male),
            "ж" => Some(Gender::Female),
            "*" => None,
            _ => invalid("пол: м, ж или *"),
        };
        let (is_whole_word, pattern) = match cols[2].strip_prefix('=') {
            Some(word) => (true, word),
            None => (false, cols[2]),
        };
        if pattern.is_empty() || pattern.to_lowercase() != pattern {
            invalid("шаблон: непустой, в нижнем регистре");
        }
        let case_modifiers = match cols.len() {
            3 => None,
            8 | 9 => Some([UNCHANGED, cols[3], cols[4], cols[5], cols[6], cols[7]]),
            _ => invalid("нужно 3 колонки (правило пола) или 8–9 (склонение)"),
        };
        let is_first_part_only = match cols.get(8) {
            None => false,
            Some(&"первая-часть") => true,
            Some(_) => invalid("метки: первая-часть"),
        };
        Rule {
            part,
            gender,
            pattern,
            is_whole_word,
            case_modifiers,
            is_first_part_only,
        }
    }

    fn matches(&self, part: PartKind, word: &str, position: Position) -> bool {
        if self.part.is_some_and(|required| required != part)
            || (self.is_first_part_only && position != Position::FirstOfCompound)
        {
            return false;
        }
        if self.is_whole_word {
            word == self.pattern
        } else {
            word.ends_with(self.pattern)
        }
    }
}

pub(crate) struct RuleTable {
    rules: Vec<Rule>,
}

impl RuleTable {
    pub(crate) fn parse(file: RulesFile) -> RuleTable {
        let rules = file
            .rows(&HEADER, 3)
            .map(|(line, columns)| Rule::parse(file, line, &columns))
            .collect();
        RuleTable { rules }
    }

    // При неизвестном поле подходят правила, в которых пол не указан.
    pub(crate) fn inflect(
        &self,
        part: PartKind,
        word: &str,
        gender: Gender,
        case: Case,
        position: Position,
    ) -> Option<String> {
        self.inflect_impl(part, word, gender, case, position, false)
    }

    pub(crate) fn inflect_exact(
        &self,
        part: PartKind,
        word: &str,
        gender: Gender,
        case: Case,
        position: Position,
    ) -> Option<String> {
        self.inflect_impl(part, word, gender, case, position, true)
    }

    fn inflect_impl(
        &self,
        part: PartKind,
        word: &str,
        gender: Gender,
        case: Case,
        position: Position,
        exact_only: bool,
    ) -> Option<String> {
        // При нескольких совпадениях приоритет задает порядок строк в таблице.
        for rule in &self.rules {
            let Some(case_modifiers) = &rule.case_modifiers else {
                continue;
            };
            if (exact_only && !rule.is_whole_word)
                || rule.gender.is_some_and(|required| required != gender)
                || !rule.matches(part, word, position)
            {
                continue;
            }
            return Some(apply_modifier(word, case_modifiers[case.index()]));
        }
        None
    }

    pub(crate) fn is_listed_androgynous(&self, part: PartKind, word: &str) -> bool {
        self.rules.iter().any(|rule| {
            rule.case_modifiers.is_none()
                && rule.is_whole_word
                && rule.gender.is_none()
                && rule.matches(part, word, Position::Single)
        })
    }

    // Возвращает пол из первого подходящего правила. Звездочка дает `Some(Gender::Unknown)`,
    // отсутствие правила - `None`.
    pub(crate) fn gender(&self, part: PartKind, word: &str) -> Option<Gender> {
        self.rules
            .iter()
            .find(|rule| {
                rule.case_modifiers.is_none() && rule.matches(part, word, Position::Single)
            })
            .map(|rule| rule.gender.unwrap_or(Gender::Unknown))
    }
}

const UNCHANGED: &str = ".";

// Точка сохраняет исходное слово. Каждый начальный дефис удаляет один символ с конца слова.
// Остаток записи дописываем к основе. Например, правило "-ы" меняет "Анна" на "Анны".
fn apply_modifier(word: &str, modifier: &str) -> String {
    if modifier == UNCHANGED {
        return word.to_string();
    }
    let mut stem = word.chars();
    let mut ending = modifier;
    while let Some(rest) = ending.strip_prefix('-') {
        stem.next_back();
        ending = rest;
    }
    let stem = stem.as_str();
    let mut out = String::with_capacity(stem.len() + ending.len());
    out.push_str(stem);
    out.push_str(ending);
    out
}
