//! В словарном ключе строчные русские буквы, латинские a-z, цифры, дефис и апостроф
//! занимают по одному байту. Остальные символы ASCII записываются с префиксом ESC,
//! а символы вне ASCII и основного алфавита сохраняют свою запись в UTF-8.
//! Нулевой байт зарезервирован для перехода к значению ключа в автомате.

const ESC: u8 = 0x7F;
const ESCAPED_NUL: u8 = 0x80;
const ESCAPED_ESC: u8 = 0x81;

const DIGIT0: u8 = 3;
const LATIN_A: u8 = DIGIT0 + 10;
const CYR_A: u8 = LATIN_A + 26;
pub(crate) const YE: u8 = CYR_A + 5;
pub(crate) const YO: u8 = CYR_A + 32;

// Ищет первое вхождение буквы "е" в закодированном ключе.
// Такой же байт после ESC обозначает запятую.
pub(super) fn first_ye(bytes: &[u8]) -> Option<usize> {
    let mut start = 0;
    loop {
        let at = start + bytes[start..].iter().position(|&byte| byte == YE)?;
        if at == 0 || bytes[at - 1] != ESC {
            return Some(at);
        }
        start = at + 1;
    }
}

#[inline]
pub(crate) fn encode_char(ch: char) -> Option<u8> {
    Some(match ch {
        '\'' => 1,
        '-' => 2,
        '0'..='9' => DIGIT0 + (ch as u8 - b'0'),
        'a'..='z' => LATIN_A + (ch as u8 - b'a'),
        'а'..='я' => CYR_A + (ch as u32 - 'а' as u32) as u8,
        'ё' => YO,
        _ => return None,
    })
}

#[inline]
pub(crate) fn decode_byte(code: u8) -> Option<char> {
    Some(match code {
        1 => '\'',
        2 => '-',
        DIGIT0..LATIN_A => (b'0' + (code - DIGIT0)) as char,
        LATIN_A..CYR_A => (b'a' + (code - LATIN_A)) as char,
        CYR_A..YO => char::from_u32('а' as u32 + (code - CYR_A) as u32)?,
        YO => 'ё',
        _ => return None,
    })
}

// Короткие ключи хранятся во встроенном буфере без выделения памяти в куче.
pub(crate) struct SmallBuf {
    len: usize,
    stack: [u8; SmallBuf::INLINE_CAPACITY],
    heap: Vec<u8>,
}

impl SmallBuf {
    pub(crate) const INLINE_CAPACITY: usize = 64;

    #[inline]
    pub(crate) fn new() -> SmallBuf {
        SmallBuf {
            len: 0,
            stack: [0; SmallBuf::INLINE_CAPACITY],
            heap: Vec::new(),
        }
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[u8] {
        if self.len <= Self::INLINE_CAPACITY {
            &self.stack[..self.len]
        } else {
            &self.heap
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn extend_from_slice(&mut self, bytes: &[u8]) {
        let new_len = self.len + bytes.len();
        if new_len <= Self::INLINE_CAPACITY {
            self.stack[self.len..new_len].copy_from_slice(bytes);
        } else {
            // При переходе в динамический буфер копируем туда уже записанную часть ключа.
            if self.len <= Self::INLINE_CAPACITY {
                self.heap.extend_from_slice(&self.stack[..self.len]);
            }
            self.heap.extend_from_slice(bytes);
        }
        self.len = new_len;
    }

    #[inline]
    pub(crate) fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        if self.len > Self::INLINE_CAPACITY {
            if len <= Self::INLINE_CAPACITY {
                self.stack[..len].copy_from_slice(&self.heap[..len]);
                self.heap.clear();
            } else {
                self.heap.truncate(len);
            }
        }
        self.len = len;
    }
}

pub(crate) struct WordKey<'a> {
    pub(crate) text: &'a str,
    bytes: SmallBuf,
    pub(crate) has_ye: bool,
}

impl<'a> WordKey<'a> {
    #[inline]
    pub(crate) fn new(text: &'a str) -> Self {
        let mut bytes = SmallBuf::new();
        let mut has_ye = false;
        for ch in text.chars() {
            if let Some(code) = encode_char(ch) {
                has_ye |= code == YE;
                if bytes.len < SmallBuf::INLINE_CAPACITY {
                    bytes.stack[bytes.len] = code;
                    bytes.len += 1;
                } else {
                    bytes.extend_from_slice(&[code]);
                }
            } else if ch.is_ascii() {
                // Используем отдельные коды для NUL и ESC, чтобы не записывать
                // нулевой байт и не путать данные с префиксом ESC.
                let escaped = match ch {
                    '\0' => ESCAPED_NUL,
                    '\x7F' => ESCAPED_ESC,
                    _ => ch as u8,
                };
                bytes.extend_from_slice(&[ESC, escaped]);
            } else {
                let mut utf8 = [0u8; 4];
                bytes.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
            }
        }
        Self {
            text,
            bytes,
            has_ye,
        }
    }

    /// Кодирует непустую строку из основного алфавита, если ее запись в UTF-8
    /// помещается во встроенный буфер.
    #[inline]
    pub(crate) fn try_short_token(text: &'a str) -> Option<Self> {
        if text.is_empty() || text.len() > SmallBuf::INLINE_CAPACITY {
            return None;
        }
        let mut bytes = SmallBuf::new();
        let mut has_ye = false;
        for (slot, ch) in bytes.stack.iter_mut().zip(text.chars()) {
            let code = encode_char(ch)?;
            *slot = code;
            bytes.len += 1;
            has_ye |= code == YE;
        }
        Some(Self {
            text,
            bytes,
            has_ye,
        })
    }

    /// Приводит русские и латинские буквы основного алфавита к нижнему регистру.
    /// Кодирует слово для поиска в словаре, если исходная строка помещается в буфер.
    pub(crate) fn try_folded_short_token(
        word: &str,
        buffer: &'a mut [u8; SmallBuf::INLINE_CAPACITY],
    ) -> Option<Self> {
        let lower = buffer.get_mut(..word.len())?;
        if word.is_empty() {
            return None;
        }
        lower.copy_from_slice(word.as_bytes());
        let mut bytes = SmallBuf::new();
        let mut has_ye = false;
        for (slot, (offset, ch)) in bytes.stack.iter_mut().zip(word.char_indices()) {
            let code = if let Some(code) = encode_char(ch) {
                code
            } else {
                // Прописная и строчная буквы здесь занимают одинаковое число байтов UTF-8.
                let folded = match ch {
                    'А'..='Я' => char::from_u32(ch as u32 + ('а' as u32 - 'А' as u32))?,
                    'Ё' => 'ё',
                    'A'..='Z' => ch.to_ascii_lowercase(),
                    _ => return None,
                };
                folded.encode_utf8(&mut lower[offset..]);
                encode_char(folded)?
            };
            *slot = code;
            bytes.len += 1;
            has_ye |= code == YE;
        }
        Some(Self {
            text: std::str::from_utf8(lower).ok()?,
            bytes,
            has_ye,
        })
    }

    #[inline]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.bytes.as_slice()
    }
}

pub(crate) fn encode_word(word: &str) -> SmallBuf {
    WordKey::new(word).bytes
}

/// Кодирует короткую строку из словарного алфавита для поиска без учета регистра.
#[inline]
pub(crate) fn short_lookup_bytes<'a>(
    word: &str,
    buffer: &'a mut [u8; SmallBuf::INLINE_CAPACITY],
) -> Option<&'a [u8]> {
    if word.is_empty() || word.len() > buffer.len() {
        return None;
    }
    let mut len = 0;
    for (slot, ch) in buffer.iter_mut().zip(word.chars()) {
        *slot = match ch {
            // Диапазоны от А до Я и от а до я занимают два соседних блока по 32 символа.
            'А'..='я' => CYR_A + ((ch as u32 - 'А' as u32) % 32) as u8,
            'Ё' | 'ё' => YO,
            'A'..='Z' => LATIN_A + (ch as u8 - b'A'),
            _ => encode_char(ch)?,
        };
        len += 1;
    }
    Some(&buffer[..len])
}

// Дописывает в `out` декодированный ключ, пропуская неизвестные коды и неверные
// последовательности UTF-8.
pub(crate) fn decode_word(out: &mut String, bytes: &[u8]) {
    let mut at = 0;
    while at < bytes.len() {
        let end = (at + symbol_width(bytes[at])).min(bytes.len());
        if let Some(letter) = decode_symbol(&bytes[at..end]) {
            out.push(letter);
        }
        at = end;
    }
}

pub(super) fn symbol_width(first: u8) -> usize {
    match first {
        ESC | 0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xff => 4,
        _ => 1,
    }
}

pub(super) fn decode_symbol(bytes: &[u8]) -> Option<char> {
    match bytes {
        [basic] => decode_byte(*basic),
        [ESC, escaped] => match *escaped {
            ESCAPED_NUL => Some('\0'),
            ESCAPED_ESC => Some(ESC as char),
            byte if byte.is_ascii() => Some(byte as char),
            _ => None,
        },
        utf8 => std::str::from_utf8(utf8).ok()?.chars().next(),
    }
}

pub(crate) fn decode_to_string(bytes: &[u8]) -> String {
    let mut word = String::with_capacity(bytes.len() * 2);
    decode_word(&mut word, bytes);
    word
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_is_reversible_for_every_unicode_scalar() {
        for value in 0..=0x10ffff {
            let Some(ch) = char::from_u32(value) else {
                continue;
            };
            let text = ch.to_string();
            let key = WordKey::new(&text);
            assert!(!key.as_bytes().contains(&0), "{value:x}");
            assert_eq!(decode_to_string(key.as_bytes()), text, "{value:x}");
            assert_eq!(key.has_ye, ch == 'е', "{value:x}");
        }
    }

    #[test]
    fn encoded_word_tracks_ye_on_both_sides_of_the_stack_boundary() {
        // Байты запятой и буквы "е" различаются только префиксом ESC.
        for len in [0, 1, 63, 64, 65] {
            for ending in [",ё🙂", "е,ё🙂", ",ё🙂е"] {
                let word = format!("{}{ending}", "а".repeat(len));
                let key = WordKey::new(&word);
                assert_eq!(key.has_ye, word.contains('е'));
                let expected = word.find('е').map(|at| encode_word(&word[..at]).len());
                assert_eq!(first_ye(key.as_bytes()), expected);
                assert_eq!(decode_to_string(key.as_bytes()), word);
            }
        }
    }

    #[test]
    fn short_tokens_have_the_same_encoding_as_normalized_words() {
        let limit = SmallBuf::INLINE_CAPACITY;
        for word in [
            "е",
            "ёлка",
            "её",
            "по-русски",
            "a'9",
            &"е".repeat(limit / 2),
            &"a".repeat(limit),
        ] {
            let key = WordKey::try_short_token(word).unwrap();
            let expected = WordKey::new(word);
            assert_eq!(key.as_bytes(), expected.as_bytes());
            assert_eq!(key.has_ye, expected.has_ye);
        }
        for word in [
            "",
            "Елена",
            "ΙΣ",
            "İ",
            "два слова",
            "е\0",
            "е,",
            "е\u{308}",
            &"a".repeat(limit + 1),
        ] {
            assert!(WordKey::try_short_token(word).is_none());
        }
    }

    #[test]
    fn short_lookup_bytes_match_normalized_keys_in_either_case() {
        let mut buffer = [0; SmallBuf::INLINE_CAPACITY];
        for ch in ('А'..='я')
            .chain(['Ё', 'ё'])
            .chain('A'..='Z')
            .chain('a'..='z')
        {
            let word = format!("ё{ch}Е-1'");
            let lower = word.to_lowercase();
            assert_eq!(
                short_lookup_bytes(&word, &mut buffer).unwrap(),
                WordKey::new(&lower).as_bytes()
            );
        }
        let word = "Ё".repeat(buffer.len() / 2);
        assert_eq!(
            short_lookup_bytes(&word, &mut buffer).unwrap(),
            &[YO; SmallBuf::INLINE_CAPACITY / 2]
        );
        for rejected in [
            "",
            &format!("{word}A"),
            "А а",
            "Е\u{308}",
            "Ёİ",
            "А\0",
            "ΌΣ",
        ] {
            assert!(short_lookup_bytes(rejected, &mut buffer).is_none());
        }
    }

    #[test]
    fn small_buffer_survives_repeated_stack_heap_transitions() {
        let mut actual = SmallBuf::new();
        let mut expected = Vec::new();
        for length in [0, 63, 1, 1, 200, 0, 64, 65] {
            let bytes: Vec<_> = (0..length).map(|i| (i % 256) as u8).collect();
            actual.extend_from_slice(&bytes);
            expected.extend_from_slice(&bytes);
            assert_eq!(actual.as_slice(), expected);
            for keep in [65, 64, 63, 0] {
                actual.truncate(keep);
                expected.truncate(keep);
                assert_eq!(actual.as_slice(), expected);
            }
        }
    }
}
