//! Морфологический разбор слов по словарю и по образцу других слов.
//!
//! Анализатор останавливается, как только очередной этап дал хотя бы один разбор.
//! Например, на первом этапе он ищет слово в словаре и проверяет, может ли оно быть инициалом.
//! Запись римскими цифрами может получить два разбора - римское число (`ROMN`) и текст на латинице (`LATN`).
//! На последнем этапе анализатор объединяет разборы по неизвестной приставке
//! и по совпадению последних букв слова со словарными образцами.

pub(crate) mod grammar;
pub(crate) mod parse;
pub(crate) mod tag;

mod distance;
mod morph;

pub(crate) use morph::MAX_SUGGEST_DISTANCE;
pub use morph::{Analyzer, analyzer};

/// Не удалось загрузить встроенный морфологический словарь или базу имен.
#[derive(Debug)]
pub struct Error {
    source: crate::dict::Error,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.source.fmt(f)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl From<crate::dict::Error> for Error {
    fn from(error: crate::dict::Error) -> Error {
        Error { source: error }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::OnceLock;

    use super::Analyzer;
    use crate::{Grammeme as G, Parse};

    pub(crate) fn dictionary() -> &'static Analyzer {
        static MORPH: OnceLock<Analyzer> = OnceLock::new();
        MORPH.get_or_init(|| super::analyzer().unwrap())
    }

    pub(crate) fn selected<'a>(
        morph: &'a Analyzer,
        word: &str,
        lemma: &str,
        features: &[G],
    ) -> Parse<'a> {
        let parses = morph.parse_raw(word);
        parses
            .iter()
            .find(|parse| {
                parse.normal_form() == lemma
                    && features
                        .iter()
                        .all(|&feature| parse.tag().contains(feature))
            })
            .cloned()
            .unwrap_or_else(|| {
                panic!("нет разбора {word:?}: {lemma:?}, {features:?}; найдено: {parses:?}")
            })
    }
}
