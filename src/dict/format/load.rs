use std::ops::Range;

use super::tables::{
    EntryTable, ParadigmTable, StringTable, unpack_form, unpack_pred_entry, unpack_tag_prob_entry,
    unpack_word_entry,
};
use super::{Dictionary, Error, FORMAT_VERSION, MAGIC};
use crate::dawg::WordMap;
use crate::dict::bytes::FieldReader;

mod section {
    pub const TAGS: u32 = 3;
    pub const SUFFIXES: u32 = 4;
    pub const PREFIXES: u32 = 5;
    pub const PARADIGMS: u32 = 6;
    pub const WORDS: u32 = 7;
    pub const PREDICTION: u32 = 8;
    pub const WORD_LISTS: u32 = 9;
    pub const PRED_LISTS: u32 = 10;
    pub const SPELLINGS: u32 = 11;
    pub const SPELLING_PROBS: u32 = 12;
    pub const UNWANTED: u32 = 13;
}

// Оставляем в диапазоне u16 место для тегов, которые добавляет анализатор.
const MAX_TAGS: usize = u16::MAX as usize - 256;
// Номер класса приставки хранится в одном байте.
const MAX_PREFIXES: usize = 256;

impl Dictionary {
    /// Загружает словарь из статического среза без копирования таблиц.
    pub fn from_static(data: &'static [u8]) -> Result<Dictionary, Error> {
        crate::dict::bytes::check_size(data)?;
        let header = read_section_table(data)?;
        let find = |id: u32| {
            header
                .sections
                .iter()
                .find(|(section_id, _)| *section_id == id)
                .map(|(_, range)| range.clone())
        };
        let require = |id: u32, name: &str| {
            find(id).ok_or_else(|| Error::InvalidFormat(format!("нет секции {name}")))
        };
        let automaton = |range: Range<usize>, name: &str| {
            WordMap::from_bytes(&data[range])
                .ok_or_else(|| Error::InvalidFormat(format!("секция {name}: некорректный автомат")))
        };
        let optional_automaton = |id: u32, name: &str| match find(id) {
            Some(range) if !range.is_empty() => automaton(range, name).map(Some),
            _ => Ok(None),
        };
        let entry_table = |range: Range<usize>| EntryTable(&data[range]);

        let string_table =
            |id: u32, name: &str| StringTable::parse_strings(data, require(id, name)?, name);
        let paradigms =
            ParadigmTable::parse(data, require(section::PARADIGMS, "PARADIGMS")?, "PARADIGMS")?;

        let mut dict = Dictionary {
            has_probabilities: header.has_probabilities,
            tags: string_table(section::TAGS, "TAGS")?,
            suffixes: string_table(section::SUFFIXES, "SUFFIXES")?,
            prefixes: string_table(section::PREFIXES, "PREFIXES")?,
            paradigms,
            words: automaton(require(section::WORDS, "WORDS")?, "WORDS")?,
            word_lists: entry_table(require(section::WORD_LISTS, "WORD_LISTS")?),
            prediction: optional_automaton(section::PREDICTION, "PREDICTION")?,
            pred_lists: entry_table(find(section::PRED_LISTS).unwrap_or_default()),
            spellings: optional_automaton(section::SPELLINGS, "SPELLINGS")?,
            spelling_probs: entry_table(find(section::SPELLING_PROBS).unwrap_or_default()),
            unwanted: optional_automaton(section::UNWANTED, "UNWANTED")?,
            byte_len: data.len(),
        };
        dict.validate()?;
        dict.verify()?;
        dict.words.prepare_exact_index();
        Ok(dict)
    }

    /// Проверяет структуру автоматов и длину их ключей в байтах.
    pub fn verify(&self) -> Result<(), Error> {
        let automata = [
            ("WORDS", Some(&self.words)),
            ("PREDICTION", self.prediction.as_ref()),
            ("SPELLINGS", self.spellings.as_ref()),
            ("UNWANTED", self.unwanted.as_ref()),
        ];
        for (name, map) in automata {
            let Some(map) = map else { continue };
            map.verify_graph()
                .map_err(|reason| Error::InvalidFormat(format!("автомат {name}: {reason}")))?;
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), Error> {
        self.validate_tags()?;
        self.validate_paradigms()?;
        self.validate_entry_lists()?;
        self.validate_map_values()
    }

    fn validate_tags(&self) -> Result<(), Error> {
        let invalid = |message: String| Err(Error::InvalidFormat(message));
        if self.tags.len() > MAX_TAGS {
            return invalid(format!("тегов {} — больше {MAX_TAGS}", self.tags.len()));
        }
        for tag_id in 0..self.tags.len() {
            let tag = self.tags.str(tag_id);
            for name in tag.split([',', ' ']).filter(|name| !name.is_empty()) {
                // GNdr и Ms-f допустимы в тексте тега OpenCorpora. При разборе граммем
                // пропускаем оба кода. Общему роду соответствует строчный код ms-f.
                if !matches!(name, "GNdr" | "Ms-f") && crate::Grammeme::from_name(name).is_none() {
                    return invalid(format!("тег {tag_id}: неизвестная граммема {name}"));
                }
            }
        }
        Ok(())
    }

    fn validate_paradigms(&self) -> Result<(), Error> {
        let invalid = |message: String| Err(Error::InvalidFormat(message));
        if self.prefixes.len() > MAX_PREFIXES {
            return invalid(format!(
                "приставок {} — больше {MAX_PREFIXES}",
                self.prefixes.len()
            ));
        }
        for table in [&self.suffixes, &self.prefixes] {
            if (0..table.len()).any(|index| crate::limits::word_too_long(table.str(index))) {
                return invalid(format!(
                    "приставка или окончание длиннее {} символов",
                    crate::limits::MAX_WORD_CHARS
                ));
            }
        }
        if self.paradigms.len() > u16::MAX as usize + 1 {
            return invalid(format!("парадигм {} — больше 65536", self.paradigms.len()));
        }
        for (form_index, &form) in self.paradigms.items.iter().enumerate() {
            let (suffix_id, tag_id, prefix_id) = unpack_form(form);
            if suffix_id as usize >= self.suffixes.len()
                || tag_id as usize >= self.tags.len()
                || prefix_id as usize >= self.prefixes.len()
            {
                return invalid(format!(
                    "форма {form_index}: окончание, тег или приставка вне таблиц"
                ));
            }
        }
        Ok(())
    }

    fn validate_entry_lists(&self) -> Result<(), Error> {
        let paradigm_lens: Vec<usize> = (0..self.paradigms.len())
            .map(|paradigm_index| self.paradigms.entry(paradigm_index).len())
            .collect();
        if let Some(paradigm_id) = paradigm_lens
            .iter()
            .position(|&len| len > u16::MAX as usize + 1)
        {
            return Err(Error::InvalidFormat(format!(
                "парадигма {paradigm_id}: больше 65536 форм"
            )));
        }
        let form_exists = |paradigm_id: u16, form_index: u16| {
            paradigm_lens
                .get(paradigm_id as usize)
                .is_some_and(|&len| (form_index as usize) < len)
        };
        self.word_lists.validate("WORD_LISTS", |entry| {
            let (paradigm_id, form_index, _) = unpack_word_entry(entry);
            form_exists(paradigm_id, form_index)
        })?;
        self.pred_lists.validate("PRED_LISTS", |entry| {
            let (prefix_class, paradigm_id, form_index, _) = unpack_pred_entry(entry);
            usize::from(prefix_class) < self.prefixes.len() && form_exists(paradigm_id, form_index)
        })?;
        self.spelling_probs.validate("SPELLING_PROBS", |entry| {
            (unpack_tag_prob_entry(entry).0 as usize) < self.tags.len()
        })
    }

    fn validate_map_values(&self) -> Result<(), Error> {
        for (name, map, lists) in [
            ("WORDS", Some(&self.words), &self.word_lists),
            ("PREDICTION", self.prediction.as_ref(), &self.pred_lists),
            ("SPELLINGS", self.spellings.as_ref(), &self.spelling_probs),
        ] {
            if let Some(map) = map
                && !map.values_are_valid(|row| lists.has_list(row))
            {
                return Err(Error::InvalidFormat(format!(
                    "автомат {name}: значение не указывает на начало списка"
                )));
            }
        }
        if let Some(map) = &self.unwanted
            && !map.values_are_valid(|code| code == 0)
        {
            return Err(Error::InvalidFormat(
                "автомат UNWANTED: недопустимое значение".into(),
            ));
        }
        Ok(())
    }
}

struct Header {
    has_probabilities: bool,
    sections: Vec<(u32, Range<usize>)>,
}

fn read_section_table(data: &[u8]) -> Result<Header, Error> {
    let invalid = |message: &str| Error::InvalidFormat(message.to_string());
    let header_truncated = || invalid("заголовок обрезан");
    let table_truncated = || invalid("таблица секций обрезана");
    if !data.starts_with(MAGIC) {
        return Err(invalid("нет сигнатуры RUMORPH"));
    }
    let mut header = FieldReader::new(data, MAGIC.len()..data.len());
    let version = header.u32().ok_or_else(header_truncated)?;
    if version != FORMAT_VERSION {
        return Err(Error::UnsupportedVersion {
            found: version,
            expected: FORMAT_VERSION,
        });
    }
    let section_count = header.u32().ok_or_else(header_truncated)?;
    let flags = header.u64().ok_or_else(header_truncated)?;
    let has_probabilities = match flags {
        0 => false,
        1 => true,
        _ => return Err(invalid("неизвестные флаги словаря")),
    };
    let mut sections = Vec::new();
    for _ in 0..section_count {
        let id = header.u32().ok_or_else(table_truncated)?;
        let _reserved = header.u32().ok_or_else(table_truncated)?;
        let range = header
            .section_range("таблица секций обрезана")
            .map_err(invalid)?;
        sections.push((id, range));
    }
    Ok(Header {
        has_probabilities,
        sections,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_rejects_version_three() {
        assert!(matches!(
            Dictionary::from_static(b"RUMORPH\0\x03\0\0\0"),
            Err(Error::UnsupportedVersion {
                found: 3,
                expected: 4
            })
        ));
    }

    #[test]
    fn embedded_dictionary_contains_only_runtime_sections() {
        let header = read_section_table(crate::data::DICT).unwrap();
        assert!(header.has_probabilities);
        let mut ids: Vec<_> = header.sections.into_iter().map(|(id, _)| id).collect();
        ids.sort_unstable();
        assert_eq!(ids, (section::TAGS..=section::UNWANTED).collect::<Vec<_>>());
    }

    #[test]
    fn unknown_grammemes_in_tags_reject_otherwise_valid_dictionaries() {
        let data = crate::data::DICT;
        let tags = read_section_table(data)
            .unwrap()
            .sections
            .into_iter()
            .find(|(id, _)| *id == section::TAGS)
            .unwrap()
            .1;
        // Подменяем код граммемы, сохраняя длину записи и все ссылки в файле.
        for name in ["NOUN", "nomn", "masc", "Pltm"] {
            let mut damaged = data.to_vec();
            let at = tags.start
                + data[tags.clone()]
                    .windows(name.len())
                    .position(|bytes| bytes == name.as_bytes())
                    .unwrap();
            damaged[at..at + name.len()].fill(b'X');
            let error = Dictionary::from_static(damaged.leak()).unwrap_err();
            assert!(
                matches!(error, Error::InvalidFormat(ref message)
                if message.contains("неизвестная граммема XXXX")),
                "{name}: {error}"
            );
        }
    }

    #[test]
    fn prediction_entries_require_an_existing_prefix_class() {
        let data = crate::data::DICT;
        let sections = read_section_table(data).unwrap().sections;
        let range = |id| {
            sections
                .iter()
                .find(|(kind, _)| *kind == id)
                .unwrap()
                .1
                .clone()
        };
        let prefixes =
            StringTable::parse_strings(data, range(section::PREFIXES), "PREFIXES").unwrap();
        let first_missing = u8::try_from(prefixes.len()).unwrap();
        let mut damaged = data.to_vec();
        // В записи PRED_LISTS класс приставки занимает пятый байт.
        damaged[range(section::PRED_LISTS).start + 4] = first_missing;
        assert!(matches!(
            Dictionary::from_static(damaged.leak()),
            Err(Error::InvalidFormat(message)) if message.contains("PRED_LISTS, запись 0")
        ));
    }

    #[test]
    fn existing_gender_annotations_remain_compatible() {
        let dict = Dictionary::from_static(crate::data::DICT).unwrap();
        for name in ["GNdr", "Ms-f"] {
            assert!((0..dict.tag_count()).any(|id| {
                dict.tag_str(id as u16)
                    .split([',', ' '])
                    .any(|token| token == name)
            }));
        }
    }
}
