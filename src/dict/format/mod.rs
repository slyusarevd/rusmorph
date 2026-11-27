//! Загрузка таблиц словаря, чтение парадигм и поиск словоформ.

use std::fmt;

use crate::dawg::WordMap;

mod load;
mod lookup;
mod tables;

use tables::{EntryTable, FORM_LEN, ParadigmTable, StringTable, unpack_form};

pub(crate) const MAGIC: &[u8; 8] = b"RUMORPH\0";
pub(crate) const FORMAT_VERSION: u32 = 4;

/// Ошибки чтения словаря.
#[derive(Debug)]
pub enum Error {
    /// Данные повреждены или не соответствуют формату словаря.
    InvalidFormat(String),
    /// Версия формата не поддерживается.
    UnsupportedVersion {
        /// Версия формата в файле.
        found: u32,
        /// Поддерживаемая версия.
        expected: u32,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidFormat(message) => write!(f, "неверный формат словаря: {message}"),
            Error::UnsupportedVersion { found, expected } => write!(
                f,
                "версия формата {found} не поддерживается (ожидается {expected})"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// Неизменяемый словарь для поиска словоформ, чтения тегов и парадигм.
pub struct Dictionary {
    byte_len: usize,
    has_probabilities: bool,
    tags: StringTable<'static>,
    suffixes: StringTable<'static>,
    prefixes: StringTable<'static>,
    paradigms: ParadigmTable<'static>,
    words: WordMap<&'static [u8]>,
    word_lists: EntryTable<'static>,
    prediction: Option<WordMap<&'static [u8]>>,
    pred_lists: EntryTable<'static>,
    spellings: Option<WordMap<&'static [u8]>>,
    spelling_probs: EntryTable<'static>,
    unwanted: Option<WordMap<&'static [u8]>>,
}

impl fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dictionary")
            .field("paradigm_count", &self.paradigms.len())
            .field("tag_count", &self.tags.len())
            .field("has_probabilities", &self.has_probabilities)
            .field("bytes", &self.byte_len)
            .finish()
    }
}

/// Шаблон, по которому строится одна словоформа парадигмы.
#[derive(Debug, Clone, Copy)]
pub struct FormRef<'a> {
    /// Окончание.
    pub suffix: &'a str,
    /// Приставка этой формы.
    pub prefix: &'a str,
    /// Номер тега в таблице.
    pub tag_id: u16,
}

/// Шаблоны форм одной лексемы в порядке, заданном словарем.
#[derive(Clone, Copy)]
pub struct Paradigm<'a> {
    dict: &'a Dictionary,
    forms: &'a [[u8; FORM_LEN]],
}

impl fmt::Debug for Paradigm<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.forms()).finish()
    }
}

impl<'a> Paradigm<'a> {
    /// Число форм.
    pub fn len(&self) -> usize {
        self.forms.len()
    }

    #[inline]
    fn form_ids(&self, form_index: usize) -> (u16, u16, u16) {
        assert!(
            form_index < self.forms.len(),
            "номер формы {form_index} вне парадигмы длиной {}",
            self.forms.len()
        );
        unpack_form(self.forms[form_index])
    }

    #[inline]
    pub(crate) fn tag_id(&self, form_index: usize) -> u16 {
        self.form_ids(form_index).1
    }

    #[inline]
    pub(crate) fn suffix(&self, form_index: usize) -> &'a str {
        let suffix_id = self.form_ids(form_index).0;
        self.dict.suffixes.str(suffix_id as usize)
    }

    /// Возвращает шаблон формы по индексу. Нумерация начинается с нуля.
    ///
    /// # Panics
    ///
    /// Вызывает панику, если индекс выходит за границы парадигмы.
    pub fn form(&self, form_index: usize) -> FormRef<'a> {
        let (suffix_id, tag_id, prefix_id) = self.form_ids(form_index);
        FormRef {
            suffix: self.dict.suffixes.str(suffix_id as usize),
            prefix: self.dict.prefixes.str(prefix_id as usize),
            tag_id,
        }
    }

    /// Перебирает шаблоны форм в словарном порядке.
    pub fn forms(&self) -> impl Iterator<Item = FormRef<'a>> + 'a {
        let this = *self;
        (0..self.forms.len()).map(move |form_index| this.form(form_index))
    }
}

impl Dictionary {
    /// Возвращает число записей в таблице тегов.
    pub fn tag_count(&self) -> usize {
        self.tags.len()
    }

    /// Возвращает текст тега по номеру или пустую строку при выходе за границы таблицы.
    #[inline]
    pub fn tag_str(&self, tag_id: u16) -> &str {
        self.tags.str(tag_id as usize)
    }

    /// Возвращает число записей в таблице приставок.
    pub fn prefix_count(&self) -> usize {
        self.prefixes.len()
    }

    /// Возвращает приставку по номеру или пустую строку при выходе за границы таблицы.
    pub fn prefix_str(&self, prefix_id: u16) -> &str {
        self.prefixes.str(prefix_id as usize)
    }

    /// Возвращает парадигму по номеру.
    ///
    /// # Panics
    ///
    /// Вызывает панику, если парадигмы с таким номером нет в словаре.
    #[inline]
    pub fn paradigm(&self, paradigm_id: u16) -> Paradigm<'_> {
        let paradigm_index = paradigm_id as usize;
        assert!(
            paradigm_index < self.paradigms.len(),
            "парадигма {paradigm_index} вне словаря"
        );
        Paradigm {
            dict: self,
            forms: self.paradigms.entry(paradigm_index),
        }
    }

    /// Возвращает номер тега указанной формы.
    #[inline]
    pub fn form_tag_id(&self, paradigm_id: u16, form_index: u16) -> u16 {
        self.paradigm(paradigm_id).tag_id(form_index as usize)
    }

    /// Возвращает пару `(приставка, окончание)` указанной формы.
    #[inline]
    pub fn form_affixes(&self, paradigm_id: u16, form_index: u16) -> (&str, &str) {
        let (suffix_id, _, prefix_id) = self.paradigm(paradigm_id).form_ids(form_index as usize);
        (
            self.prefixes.str(prefix_id as usize),
            self.suffixes.str(suffix_id as usize),
        )
    }

    /// Возвращает основу, если приставка и окончание совпадают с шаблоном формы.
    pub fn stem<'w>(&self, word: &'w str, paradigm_id: u16, form_index: u16) -> Option<&'w str> {
        let (prefix, suffix) = self.form_affixes(paradigm_id, form_index);
        word.strip_prefix(prefix)?.strip_suffix(suffix)
    }

    /// Собирает словоформу из приставки, основы `stem` и окончания.
    pub fn build_form(&self, stem: &str, paradigm_id: u16, form_index: u16) -> String {
        let (prefix, suffix) = self.form_affixes(paradigm_id, form_index);
        let mut form = String::with_capacity(prefix.len() + stem.len() + suffix.len());
        form.push_str(prefix);
        form.push_str(stem);
        form.push_str(suffix);
        form
    }

    /// Находит основу исходной словоформы и строит по ней первую форму парадигмы.
    pub fn normal_form(&self, word: &str, paradigm_id: u16, form_index: u16) -> Option<String> {
        let stem = self.stem(word, paradigm_id, form_index)?;
        Some(self.build_form(stem, paradigm_id, 0))
    }
}
