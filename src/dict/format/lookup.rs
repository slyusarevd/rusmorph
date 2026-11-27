use super::Dictionary;
use super::tables::{unpack_pred_entry, unpack_tag_prob_entry, unpack_word_entry};
use crate::dawg::{ROOT_INDEX, WordMap};
use crate::dict::key::{self, SmallBuf, WordKey};
use crate::limits;

pub(crate) struct WordEntries<'a>(&'a [[u8; 8]]);

impl WordEntries<'_> {
    pub(crate) fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = (u16, u16, u32)> + ExactSizeIterator + '_ {
        self.0
            .iter()
            .map(|&row| unpack_word_entry(u64::from_le_bytes(row)))
    }
}

impl Dictionary {
    // В коротком ключе из основного алфавита каждый символ занимает ровно один байт.
    pub(crate) fn contains_short_word(&self, bytes: &[u8]) -> bool {
        self.words.contains(bytes) || (bytes.contains(&key::YE) && self.contains_yo_variant(bytes))
    }

    pub(crate) fn contains_word(&self, key: &WordKey<'_>) -> bool {
        let bytes = key.as_bytes();
        self.words.contains(bytes) || (key.has_ye && self.contains_yo_variant(bytes))
    }

    fn contains_yo_variant(&self, bytes: &[u8]) -> bool {
        let mut found = false;
        walk_similar(
            &self.words,
            ROOT_INDEX,
            bytes,
            &mut SmallBuf::new(),
            &mut |_, end| {
                found = self.words.key_value_at(end).is_some();
                !found
            },
        );
        found
    }

    /// Передает в `visit` разборы, сгруппированные по словарному написанию. Варианты
    /// буквы е с двумя точками образуют отдельные группы. Размер группы ограничен остатком лимита.
    pub(crate) fn lookup_word_groups(
        &self,
        key: &WordKey<'_>,
        mut visit: impl FnMut(&str, WordEntries<'_>),
    ) {
        for_each_yo_variant(&self.words, key, |spelling, first_row| {
            for chunk in self.word_lists.list_chunks(first_row as usize) {
                let count = limits::take_results(chunk.len());
                if count != 0 {
                    visit(spelling, WordEntries(&chunk[..count]));
                }
                if count != chunk.len() {
                    return false;
                }
            }
            true
        });
    }

    /// Проверяет, есть ли в словаре автомат для предсказания по конечным буквам слова.
    pub fn has_prediction(&self) -> bool {
        self.prediction.is_some()
    }

    /// Ищет образцы разбора по концу слова. Для каждой е проверяет также вариант с двумя точками.
    pub fn lookup_prediction_raw(
        &self,
        suffix: &str,
        mut on_found: impl FnMut(&str, u8, u16, u16, u64),
    ) {
        if !limits::word(suffix) {
            return;
        }
        let Some(automaton) = &self.prediction else {
            return;
        };
        for_each_yo_variant(automaton, &WordKey::new(suffix), |found, first_row| {
            for entry in self.pred_lists.list(first_row as usize) {
                if !limits::result() {
                    break;
                }
                let (prefix_class, paradigm_id, form_index, count) = unpack_pred_entry(entry);
                on_found(found, prefix_class, paradigm_id, form_index, count);
            }
            true
        });
    }

    pub(crate) fn is_unwanted(&self, normal_form: &str) -> bool {
        if !limits::word(normal_form) {
            return false;
        }
        self.unwanted.as_ref().is_some_and(|map| {
            let encoded = key::encode_word(normal_form);
            map.contains(encoded.as_slice())
        })
    }

    /// Проверяет по метаданным, есть ли в словаре оценки вероятности разборов.
    pub fn has_probabilities(&self) -> bool {
        self.has_probabilities
    }

    pub(crate) fn spelling_probabilities_raw(
        &self,
        key: &WordKey<'_>,
    ) -> Option<impl Iterator<Item = (u16, u32)> + '_> {
        if !limits::word(key.text) {
            return None;
        }
        let automaton = self.spellings.as_ref()?;
        let first_row = automaton.get(key.as_bytes())? as usize;
        Some(
            self.spelling_probs
                .list(first_row)
                .take_while(|_| limits::charge(1))
                .map(unpack_tag_prob_entry),
        )
    }

    pub(crate) fn fuzzy_raw(&self, word: &str, max_distance: usize) -> Vec<(String, u8)> {
        if !limits::word(word) {
            return Vec::new();
        }
        self.words.fuzzy_words(word, max_distance)
    }
}

// Ищет исходное слово и варианты, в которых словарь ставит две точки над буквой е.
// Поиск продолжается, пока `on_found` возвращает `true`.
fn for_each_yo_variant<D: AsRef<[u8]>>(
    automaton: &WordMap<D>,
    key: &WordKey<'_>,
    mut on_found: impl FnMut(&str, u32) -> bool,
) {
    let word = key.text;
    if !limits::word(word) {
        return;
    }
    let bytes = key.as_bytes();
    if !key.has_ye {
        if limits::charge(1)
            && let Some(value) = automaton.get(bytes)
        {
            on_found(word, value);
        }
        return;
    }
    let mut walked = SmallBuf::new();
    let mut decoded = String::new();
    walk_similar(
        automaton,
        ROOT_INDEX,
        bytes,
        &mut walked,
        &mut |variant_encoded, end| {
            let Some(value) = automaton.key_value_at(end) else {
                return true;
            };
            // Исходное слово не требует декодирования.
            if variant_encoded == bytes {
                on_found(word, value)
            } else {
                decoded.clear();
                key::decode_word(&mut decoded, variant_encoded);
                on_found(&decoded, value)
            }
        },
    );
}

// До ближайшей буквы е путь один. Сначала идем по ветви для е без точек (YE), затем
// по ветви для е с двумя точками (YO). Обе ветви используют один буфер пройденных букв.
// Возвращает false, когда обработчик остановил обход или исчерпан лимит работы.
fn walk_similar<D: AsRef<[u8]>>(
    automaton: &WordMap<D>,
    start: usize,
    rest: &[u8],
    walked: &mut SmallBuf,
    on_variant: &mut dyn FnMut(&[u8], usize) -> bool,
) -> bool {
    if !limits::charge(1) {
        return false;
    }
    let Some(ye_at) = key::first_ye(rest) else {
        let Some(end) = automaton.follow(start, rest) else {
            return true;
        };
        let walked_len = walked.len();
        walked.extend_from_slice(rest);
        let keep_going = on_variant(walked.as_slice(), end);
        walked.truncate(walked_len);
        return keep_going;
    };
    let (head, tail) = rest.split_at(ye_at);
    let after = &tail[1..];
    let Some(branch) = automaton.follow(start, head) else {
        return true;
    };
    let walked_len = walked.len();
    walked.extend_from_slice(head);
    let branch_len = walked.len();
    for letter in [key::YE, key::YO] {
        let Some(child) = automaton.child(branch, letter) else {
            continue;
        };
        walked.extend_from_slice(&[letter]);
        if !walk_similar(automaton, child, after, walked, on_variant) {
            walked.truncate(walked_len);
            return false;
        }
        walked.truncate(branch_len);
    }
    walked.truncate(walked_len);
    true
}
