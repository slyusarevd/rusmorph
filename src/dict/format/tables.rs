use std::ops::Range;

use super::Error;
use crate::dict::bytes::FieldReader;

// У последней записи списка установлен старший бит.
const LAST_ENTRY: u64 = 1 << 63;
const MAX_PREDICTION_COUNT: u64 = (1 << 23) - 1;

// Возвращает номер парадигмы, индекс формы и целочисленную оценку вероятности.
#[inline]
pub(super) fn unpack_word_entry(entry: u64) -> (u16, u16, u32) {
    (
        ((entry >> 16) & 0xFFFF) as u16,
        (entry & 0xFFFF) as u16,
        ((entry >> 32) & 0x7FFF_FFFF) as u32,
    )
}

// Возвращает номер тега и целочисленную оценку вероятности.
#[inline]
pub(super) fn unpack_tag_prob_entry(entry: u64) -> (u16, u32) {
    (
        (entry & 0xFFFF) as u16,
        ((entry >> 32) & 0x7FFF_FFFF) as u32,
    )
}

// Извлекает класс приставки, номер парадигмы, индекс формы и число ее вхождений.
#[inline]
pub(super) fn unpack_pred_entry(entry: u64) -> (u8, u16, u16, u64) {
    (
        ((entry >> 32) & 0xFF) as u8,
        ((entry >> 16) & 0xFFFF) as u16,
        (entry & 0xFFFF) as u16,
        (entry >> 40) & MAX_PREDICTION_COUNT,
    )
}

pub(super) const FORM_LEN: usize = 6;

pub(super) fn unpack_form(bytes: [u8; FORM_LEN]) -> (u16, u16, u16) {
    let suffix = u16::from_le_bytes([bytes[0], bytes[1]]);
    let tag = u16::from_le_bytes([bytes[2], bytes[3]]);
    let prefix = u16::from_le_bytes([bytes[4], bytes[5]]);
    (suffix, tag, prefix)
}

pub(super) struct OffsetTable<'a, const ITEM_LEN: usize> {
    offsets: &'a [[u8; OFFSET_LEN]],
    pub(super) items: &'a [[u8; ITEM_LEN]],
}

pub(super) struct StringTable<'a> {
    offsets: &'a [[u8; OFFSET_LEN]],
    text: &'a str,
}

pub(super) type ParadigmTable<'a> = OffsetTable<'a, FORM_LEN>;

const OFFSET_LEN: usize = size_of::<u32>();

impl<'a, const ITEM_LEN: usize> OffsetTable<'a, ITEM_LEN> {
    pub(super) fn parse(data: &'a [u8], section: Range<usize>, what: &str) -> Result<Self, Error> {
        let invalid = |message: &str| Error::InvalidFormat(format!("секция {what}: {message}"));
        let mut section = FieldReader::new(data, section);
        let count = section.u32().ok_or_else(|| invalid("слишком короткая"))? as usize;
        // Два соседних смещения задают начало и конец записи в единицах ITEM_LEN.
        // Последнее смещение совпадает с числом элементов в области данных.
        let offsets = count
            .checked_add(1)
            .and_then(|offset_count| section.fields::<OFFSET_LEN>(offset_count))
            .ok_or_else(|| invalid("таблица смещений выходит за границы"))?;
        let (items, tail) = data[section.rest()].as_chunks::<ITEM_LEN>();
        if !tail.is_empty() {
            return Err(invalid("неполная запись в конце таблицы"));
        }
        let table = Self {
            offsets: data[offsets].as_chunks().0,
            items,
        };
        if table.offset_values().next() != Some(0)
            || table.offset_values().next_back() != Some(items.len())
            || !table.offset_values().is_sorted()
        {
            return Err(invalid(
                "смещения убывают или не соответствуют границам записей",
            ));
        }
        Ok(table)
    }

    fn offset_values(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.offsets
            .iter()
            .map(|&offset| u32::from_le_bytes(offset) as usize)
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    #[inline]
    pub(super) fn entry(&self, entry_index: usize) -> &'a [[u8; ITEM_LEN]] {
        let start = u32::from_le_bytes(self.offsets[entry_index]) as usize;
        let end = u32::from_le_bytes(self.offsets[entry_index + 1]) as usize;
        &self.items[start..end]
    }
}

impl<'a> StringTable<'a> {
    pub(super) fn parse_strings(
        data: &'a [u8],
        section: Range<usize>,
        what: &str,
    ) -> Result<Self, Error> {
        let table = OffsetTable::<1>::parse(data, section, what)?;
        let text = std::str::from_utf8(table.items.as_flattened())
            .map_err(|_| Error::InvalidFormat(format!("секция {what}: не UTF-8")))?;
        if !table
            .offset_values()
            .all(|offset| text.is_char_boundary(offset))
        {
            return Err(Error::InvalidFormat(format!(
                "секция {what}: смещение внутри символа UTF-8"
            )));
        }
        Ok(Self {
            offsets: table.offsets,
            text,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    // Возвращает строку по номеру или пустую строку, если такой записи нет.
    #[inline]
    pub(super) fn str(&self, index: usize) -> &'a str {
        let Some([start, end, ..]) = self.offsets.get(index..) else {
            return "";
        };
        let start = u32::from_le_bytes(*start) as usize;
        let end = u32::from_le_bytes(*end) as usize;
        &self.text[start..end]
    }
}

const ENTRY_LEN: usize = size_of::<u64>();

pub(super) struct EntryTable<'a>(pub(super) &'a [u8]);

impl<'a> EntryTable<'a> {
    // Делит список на группы до 64 записей, чтобы проверять лимит один раз на группу.
    pub(super) fn list_chunks(
        &self,
        first_row: usize,
    ) -> impl Iterator<Item = &'a [[u8; ENTRY_LEN]]> {
        const CHUNK_LEN: usize = 64;
        let mut rest = self.rows().get(first_row..).unwrap_or_default();
        std::iter::from_fn(move || {
            if rest.is_empty() {
                return None;
            }
            let (chunk, tail) = rest.split_at(CHUNK_LEN.min(rest.len()));
            if let Some(last) = chunk
                .iter()
                .position(|&row| u64::from_le_bytes(row) & LAST_ENTRY != 0)
            {
                rest = &[];
                Some(&chunk[..=last])
            } else {
                rest = tail;
                Some(chunk)
            }
        })
    }

    // Список начинается с первой записи таблицы или после записи с отметкой LAST_ENTRY.
    pub(super) fn has_list(&self, first_row: u32) -> bool {
        let rows = self.rows();
        let first = first_row as usize;
        first < rows.len() && (first == 0 || u64::from_le_bytes(rows[first - 1]) & LAST_ENTRY != 0)
    }

    pub(super) fn validate(&self, name: &str, is_valid: impl Fn(u64) -> bool) -> Result<(), Error> {
        let (rows, tail) = self.0.as_chunks::<ENTRY_LEN>();
        if !tail.is_empty() {
            return Err(Error::InvalidFormat(format!(
                "{name}: неполная запись в конце таблицы"
            )));
        }
        for (row, &entry) in rows.iter().enumerate() {
            if !is_valid(u64::from_le_bytes(entry)) {
                return Err(Error::InvalidFormat(format!(
                    "{name}, запись {row}: ссылка вне таблиц"
                )));
            }
        }
        if rows
            .last()
            .is_some_and(|&row| u64::from_le_bytes(row) & LAST_ENTRY == 0)
        {
            return Err(Error::InvalidFormat(format!(
                "{name}: последний список не закрыт"
            )));
        }
        Ok(())
    }

    #[inline]
    fn rows(&self) -> &'a [[u8; ENTRY_LEN]] {
        self.0.as_chunks().0
    }

    #[inline]
    pub(super) fn list(&self, first_row: usize) -> impl Iterator<Item = u64> + 'a {
        let rows = self.rows().get(first_row..).unwrap_or_default();
        let mut entries = rows.iter().map(|&entry| u64::from_le_bytes(entry));
        let mut is_finished = false;
        std::iter::from_fn(move || {
            if is_finished {
                return None;
            }
            let entry = entries.next()?;
            is_finished = entry & LAST_ENTRY != 0;
            Some(entry)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_lists_stop_at_their_own_last_row() {
        for len in [1, 63, 64, 65, 129] {
            let mut entries: Vec<u64> = (0..len as u64).collect();
            entries[len - 1] |= LAST_ENTRY;
            entries.push(LAST_ENTRY | 999);
            let data: Vec<u8> = entries.iter().flat_map(|row| row.to_le_bytes()).collect();
            let table = EntryTable(&data);
            let read = |first| {
                table
                    .list_chunks(first)
                    .flatten()
                    .map(|&row| u64::from_le_bytes(row))
                    .collect::<Vec<_>>()
            };
            assert_eq!(read(0), entries[..len]);
            assert_eq!(read(len), entries[len..]);
        }
    }

    #[test]
    fn string_table_reads_empty_entries_and_rejects_split_utf8_characters() {
        // Каждая из двух букв занимает 2 байта в UTF-8, а пустая строка между ними занимает 0 байт.
        let mut data: Vec<u8> = [3_u32, 0, 2, 2, 4]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        data.extend_from_slice("ёж".as_bytes());
        let table = StringTable::parse_strings(&data, 0..data.len(), "TEST").unwrap();
        assert_eq!(table.len(), 3);
        assert_eq!([0, 1, 2, 3].map(|i| table.str(i)), ["ё", "", "ж", ""]);

        data[8..12].copy_from_slice(&1_u32.to_le_bytes());
        assert!(matches!(
            StringTable::parse_strings(&data, 0..data.len(), "TEST"),
            Err(Error::InvalidFormat(_))
        ));
    }
}
