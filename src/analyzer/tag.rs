//! Грамматические признаки словоформы в формате OpenCorpora.

use std::fmt;

use crate::analyzer::grammar::{Category, Grammeme, GrammemeSet};

/// Грамматические признаки слова в выбранном разборе.
///
/// Чтобы узнать часть речи или падеж, вызовите [`pos`](Self::pos) или [`case`](Self::case).
/// Если в разборе такой признак не указан, метод вернет `None`.
///
/// ```
/// use rusmorph::Grammeme;
///
/// let morph = rusmorph::analyzer()?;
/// let parses = morph.parse("столами")?;
/// let tag = parses[0].tag();
/// assert_eq!(tag.pos(), Some(Grammeme::Noun));
/// assert_eq!(tag.grammatical_number(), Some(Grammeme::Plur));
/// assert_eq!(tag.case(), Some(Grammeme::Ablt));
/// assert_eq!(tag.tense(), None);
/// # Ok::<(), rusmorph::Error>(())
/// ```
///
/// [`as_str`](Self::as_str) возвращает исходную запись тега. `Display` выводит ее в том же виде.
/// Оператор `==` учитывает порядок признаков и пробелы. Чтобы сравнить наборы граммем,
/// используйте [`grammemes`](Self::grammemes).
#[derive(PartialEq, Eq)]
pub struct Tag {
    text: String,
    set: GrammemeSet,
}

// Разборы с этими признаками не используются для предсказания по приставкам и окончаниям.
const NON_PRODUCTIVE: GrammemeSet = GrammemeSet::EMPTY
    .with(Grammeme::Numr)
    .with(Grammeme::Npro)
    .with(Grammeme::Pred)
    .with(Grammeme::Prep)
    .with(Grammeme::Conj)
    .with(Grammeme::Prcl)
    .with(Grammeme::Intj)
    .with(Grammeme::Apro);

impl Tag {
    /// Читает коды признаков, разделенные запятыми или пробелами.
    /// Исходная строка сохраняется целиком. В набор входят только известные граммемы.
    pub(crate) fn parse(text: &str) -> Tag {
        Tag {
            text: text.to_string(),
            set: text
                .split([',', ' '])
                .filter_map(Grammeme::from_name)
                .collect(),
        }
    }

    /// Возвращает исходную запись признаков в формате OpenCorpora.
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Возвращает набор распознанных граммем тега.
    #[inline]
    pub fn grammemes(&self) -> GrammemeSet {
        self.set
    }

    /// Проверяет наличие указанного признака в теге.
    #[inline]
    pub fn contains(&self, grammeme: Grammeme) -> bool {
        self.set.contains(grammeme)
    }

    /// Проверяет, есть ли в этом разборе все указанные признаки.
    #[inline]
    pub fn contains_all(&self, required: GrammemeSet) -> bool {
        self.set.contains_all(required)
    }

    /// Возвращает часть речи.
    pub fn pos(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Pos)
    }

    pub(crate) fn animacy(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Animacy)
    }

    /// Возвращает род.
    pub fn gender(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Gender)
    }

    /// Возвращает грамматическое число.
    pub fn grammatical_number(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Number)
    }

    /// Возвращает падеж.
    pub fn case(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Case)
    }

    /// Возвращает лицо.
    pub fn person(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Person)
    }

    /// Возвращает время.
    pub fn tense(&self) -> Option<Grammeme> {
        self.set.of_category(Category::Tense)
    }

    pub(crate) fn is_productive(&self) -> bool {
        !self.set.intersects(NON_PRODUCTIVE)
    }

    // Добавляет запрошенные признаки и исключает несовместимые с ними.
    pub(crate) fn updated_grammemes(&self, required: GrammemeSet) -> GrammemeSet {
        let mut updated = self.set.union(required);
        for grammeme in required.iter() {
            updated = updated.difference(GrammemeSet::incompatible_with(grammeme));
        }
        updated
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tag({})", self.text)
    }
}
