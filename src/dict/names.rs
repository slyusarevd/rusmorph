//! Сведения о поле и частоте употребления имен, фамилий и отчеств.

use std::ops::Range;

use crate::dawg::WordMap;
use crate::dict::bytes::FieldReader;
use crate::dict::format::Error;
use crate::dict::key;

pub(crate) const MAGIC: &[u8; 8] = b"RUNAMES\0";
pub(crate) const VERSION: u32 = 3;

/// Часть ФИО
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// Имя
    FirstName,
    /// Отчество
    Patronymic,
    /// Фамилия
    Surname,
}

/// Пол, указанный в базе имен для данного написания.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameGender {
    /// Нет данных
    Unknown = 0,
    /// Мужской
    Male = 1,
    /// Женский
    Female = 2,
    /// Написание встречается и у мужчин, и у женщин с сопоставимой частотой.
    Both = 3,
}

/// Сведения из базы об имени, фамилии или отчестве.
#[derive(Debug, Clone, Copy)]
pub struct NameInfo {
    /// Пол
    pub gender: NameGender,
    /// Класс частотного веса. Например, вес от 100 до 999 относится к классу 2.
    pub frequency_class: u8,
}

impl NameInfo {
    // Биты 0-1 кодируют пол, биты 2-5 задают класс частотного веса.
    // Два старших бита зарезервированы.
    fn unpack(packed: u8) -> NameInfo {
        NameInfo {
            gender: match packed & 3 {
                1 => NameGender::Male,
                2 => NameGender::Female,
                3 => NameGender::Both,
                _ => NameGender::Unknown,
            },
            frequency_class: (packed >> 2) & 0x0F,
        }
    }
}

/// Неизменяемая база для поиска сведений об именах, фамилиях и отчествах.
pub struct NamesDb {
    byte_len: usize,
    automata: [Option<WordMap<&'static [u8]>>; 3],
    entries: &'static [u8],
}

impl std::fmt::Debug for NamesDb {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NamesDb")
            .field("entries", &self.entries.len())
            .field("bytes", &self.byte_len)
            .finish()
    }
}

impl NamesDb {
    /// Загружает базу ФИО из статического среза и готовит индексы для поиска имен и фамилий.
    pub fn from_static(data: &'static [u8]) -> Result<NamesDb, Error> {
        crate::dict::bytes::check_size(data)?;
        let invalid = |message: &str| Error::InvalidFormat(format!("база имен: {message}"));
        let truncated = || invalid("заголовок обрезан");
        if !data.starts_with(MAGIC) {
            return Err(invalid("нет сигнатуры RUNAMES"));
        }
        let mut header = FieldReader::new(data, MAGIC.len()..data.len());
        let version = header.u32().ok_or_else(truncated)?;
        if version != VERSION {
            return Err(Error::UnsupportedVersion {
                found: version,
                expected: VERSION,
            });
        }
        let entry_count = header.u32().ok_or_else(truncated)? as usize;
        let mut sections: [Range<usize>; 4] = Default::default();
        for section in &mut sections {
            *section = header.section_range("заголовок обрезан").map_err(invalid)?;
        }
        let [first_names, patronymics, surnames, entries] = sections;
        let read_automaton = |section: Range<usize>| {
            if section.is_empty() {
                return Ok(None);
            }
            WordMap::from_bytes(&data[section])
                .filter(|map| map.values_are_valid(|row| (row as usize) < entry_count))
                .map(Some)
                .ok_or_else(|| invalid("некорректный автомат или ссылка на запись"))
        };
        let automata = [
            read_automaton(first_names)?,
            read_automaton(patronymics)?,
            read_automaton(surnames)?,
        ];
        // Каждой записи в таблице соответствует один байт.
        let entries = &data[entries];
        if entries.len() != entry_count {
            return Err(invalid("длина таблицы не соответствует числу записей"));
        }
        if entries.iter().any(|entry| entry & 0xC0 != 0) {
            return Err(invalid("запись содержит зарезервированные биты"));
        }
        let mut db = NamesDb {
            byte_len: data.len(),
            automata,
            entries,
        };
        db.verify()?;
        for kind in [NameKind::FirstName, NameKind::Surname] {
            if let Some(map) = &mut db.automata[kind as usize] {
                map.prepare_exact_index();
            }
        }
        Ok(db)
    }

    /// Проверяет структуру автоматов и длину их ключей в байтах.
    pub fn verify(&self) -> Result<(), Error> {
        let names = ["имена", "отчества", "фамилии"];
        for (name, automaton) in names.into_iter().zip(&self.automata) {
            if let Some(automaton) = automaton {
                automaton.verify_graph().map_err(|reason| {
                    Error::InvalidFormat(format!("база имен, автомат \"{name}\": {reason}"))
                })?;
            }
        }
        Ok(())
    }

    // Ищет нормализованное написание в разделе базы для указанной части ФИО.
    pub(crate) fn lookup_normalized_raw(&self, kind: NameKind, word: &str) -> Option<NameInfo> {
        if !crate::limits::charge(word.len()) {
            return None;
        }
        let automaton = self.automata[kind as usize].as_ref()?;
        let key = key::encode_word(word);
        let row = automaton.get(key.as_slice())? as usize;
        self.entries.get(row).copied().map(NameInfo::unpack)
    }
}
