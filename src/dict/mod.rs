//! Загрузка встроенного морфологического словаря и базы имен.
//!
//! При загрузке проверяются границы таблиц и ссылки на их записи. В поисковых
//! автоматах загрузчик выявляет циклы и слишком длинные ключи. Длина ключа
//! измеряется в байтах. Размер каждого файла ограничен [`MAX_DICTIONARY_BYTES`].

mod bytes;
mod format;
mod fuzzy;
pub(crate) mod key;
mod names;

pub use format::{Dictionary, Error, Paradigm};
pub use names::{NameGender, NameInfo, NameKind, NamesDb};

/// Максимальный размер морфологического словаря или базы имен в байтах.
pub const MAX_DICTIONARY_BYTES: usize = 64 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaders_reject_damaged_dictionary_headers() {
        for (data, length_at, names) in [
            (crate::data::DICT, 40, false),
            (crate::data::NAMES, 24, true),
        ] {
            let load = |bytes: &'static [u8]| {
                if names {
                    NamesDb::from_static(bytes).map(|_| ())
                } else {
                    Dictionary::from_static(bytes).map(|_| ())
                }
            };

            for end in [0, 8, length_at + 7] {
                assert!(matches!(load(&data[..end]), Err(Error::InvalidFormat(_))));
            }

            let mut header = data[..12].to_vec();
            header[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(matches!(
                load(header.leak()),
                Err(Error::UnsupportedVersion {
                    found: u32::MAX,
                    ..
                })
            ));

            // Загрузчик должен отклонить секцию недопустимой длины уже при чтении заголовка.
            let mut header = data[..length_at + 8].to_vec();
            header[length_at..].copy_from_slice(&u64::MAX.to_le_bytes());
            let Err(Error::InvalidFormat(reason)) = load(header.leak()) else {
                panic!("ожидалась ошибка границ секции");
            };
            assert!(
                reason.ends_with("переполнение границ секции")
                    || reason.ends_with("длина секции не помещается в usize"),
                "{reason}"
            );
        }
    }
}
