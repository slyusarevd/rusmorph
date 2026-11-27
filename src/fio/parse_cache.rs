use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::ops::Deref;

use crate::{Analyzer, Parse};

// Кеш разборов на время одной операции с ФИО.
pub(crate) struct ParseCache<'m> {
    morph: &'m Analyzer,
    word_parses: RefCell<HashMap<String, Vec<Parse<'m>>>>,
}

impl<'m> ParseCache<'m> {
    pub(crate) fn new(morph: &'m Analyzer) -> ParseCache<'m> {
        ParseCache {
            morph,
            word_parses: RefCell::new(HashMap::new()),
        }
    }

    /// Возвращает разборы слова, уже приведенного к нижнему регистру.
    /// Возвращенный `Ref` удерживает заимствование всей таблицы. Его нужно освободить
    /// перед поиском нового слова, поскольку при промахе метод записывает разбор в кеш.
    pub(crate) fn parse(&self, word: &str) -> Ref<'_, [Parse<'m>]> {
        if let Ok(cached) = Ref::filter_map(self.word_parses.borrow(), |parses| {
            parses.get(word).map(Vec::as_slice)
        }) {
            return cached;
        }
        let parses = self.morph.parse_normalized_raw(word);
        self.word_parses
            .borrow_mut()
            .insert(word.to_string(), parses);
        Ref::map(self.word_parses.borrow(), |parses| parses[word].as_slice())
    }
}

impl Deref for ParseCache<'_> {
    type Target = Analyzer;

    fn deref(&self) -> &Analyzer {
        self.morph
    }
}
