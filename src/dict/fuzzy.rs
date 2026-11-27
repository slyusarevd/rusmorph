use super::key;
use crate::dawg::{MAX_KEY_BYTES, ROOT_INDEX, SYMBOLS_PER_BASE, WordMap};
use crate::limits;

impl<D: AsRef<[u8]>> WordMap<D> {
    pub(super) fn fuzzy_words(&self, word: &str, max_distance: usize) -> Vec<(String, u8)> {
        let query: Vec<_> = word.chars().collect();
        let max_distance = max_distance.min(3);
        let mut search = WordSearch {
            rows: (0..=query.len()).collect(),
            query: &query,
            max_distance,
            map: self,
            path: Vec::new(),
            found: Vec::new(),
        };
        search.walk(ROOT_INDEX, 0, None, 0);
        search.found
    }
}

struct WordSearch<'a, D> {
    map: &'a WordMap<D>,
    query: &'a [char],
    max_distance: usize,
    // Строка соответствует пройденной части словарного слова, столбец - префиксу
    // запроса.
    rows: Vec<usize>,
    path: Vec<u8>,
    found: Vec<(String, u8)>,
}

impl<D: AsRef<[u8]>> WordSearch<'_, D> {
    fn walk(&mut self, node: usize, row_start: usize, previous: Option<char>, symbol_start: usize) {
        if !limits::charge(SYMBOLS_PER_BASE) {
            return;
        }
        let distance = self.rows[row_start + self.query.len()];
        if symbol_start == self.path.len()
            && distance <= self.max_distance
            && self.map.key_value_at(node).is_some()
        {
            if !limits::result() {
                return;
            }
            self.found
                .push((key::decode_to_string(&self.path), distance as u8));
        }
        if self.path.len() >= MAX_KEY_BYTES {
            return;
        }
        let width = self.query.len() + 1;
        for (byte, child) in self.map.children(node) {
            if !limits::charge(width) {
                return;
            }
            self.path.push(byte);
            let symbol = &self.path[symbol_start..];
            if symbol.len() < key::symbol_width(symbol[0]) {
                // Для ESC-последовательности или символа UTF-8 нужны еще байты.
                // До конца символа расстояния остаются прежними.
                self.walk(child, row_start, previous, symbol_start);
            } else if let Some(letter) = key::decode_symbol(symbol)
                && self.advance(row_start, previous, letter)
            {
                self.walk(child, row_start + width, Some(letter), self.path.len());
            }
            self.path.pop();
        }
    }

    // Вычисляет строку для очередного символа. После возврата из ветви ту же память
    // займет строка соседней ветви. Строки общих префиксов при этом сохраняются.
    fn advance(&mut self, row_start: usize, previous: Option<char>, letter: char) -> bool {
        let width = self.query.len() + 1;
        let next_start = row_start + width;
        if self.rows.len() < next_start + width {
            self.rows.resize(next_start + width, 0);
        }
        let (parents, tail) = self.rows.split_at_mut(next_start);
        let parent = &parents[row_start..];
        let row = &mut tail[..width];
        row[0] = parent[0] + 1;
        for (index, &query_letter) in self.query.iter().enumerate() {
            let column = index + 1;
            let substitute = parent[index] + usize::from(query_letter != letter);
            let delete = parent[column] + 1;
            let insert = row[index] + 1;
            row[column] = substitute.min(delete).min(insert);
            if index > 0 && previous == Some(query_letter) && letter == self.query[index - 1] {
                // Две последние буквы поменялись местами. Считаем одну правку
                // от расстояния между префиксами, в которых еще нет обеих букв.
                let before_pair = row_start - width;
                let transpose = parents[before_pair + index - 1] + 1;
                row[column] = row[column].min(transpose);
            }
        }
        // Продолжаем ветвь, пока хотя бы один префикс запроса укладывается в порог.
        row.iter().any(|&distance| distance <= self.max_distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_map(words: &[String]) -> WordMap<Vec<u8>> {
        let mut cells = vec![0u32; 256];
        for (value, word) in words.iter().enumerate() {
            let encoded = key::encode_word(word);
            let mut at = ROOT_INDEX;
            for &byte in encoded.as_slice().iter().chain([&0]) {
                if cells[at] >> 8 == 0 {
                    let base = cells.len();
                    cells.resize(base + 256, 0);
                    cells[at] |= (base as u32) << 8;
                }
                at = (cells[at] >> 8) as usize ^ usize::from(byte);
                if byte == 0 {
                    cells[at] = (1 << 31) | ((value as u32) << 8);
                } else if cells[at] == 0 {
                    cells[at] = u32::from(byte);
                }
            }
        }
        WordMap::from_bytes(cells.into_iter().flat_map(u32::to_le_bytes).collect()).unwrap()
    }

    // Перебираем допустимые последовательности правок независимо от строк матрицы в поиске.
    fn edits(left: &[char], right: &[char]) -> usize {
        let (Some((&first, rest)), Some((&other, tail))) =
            (left.split_first(), right.split_first())
        else {
            return left.len() + right.len();
        };
        let distance = (usize::from(first != other) + edits(rest, tail))
            .min(1 + edits(rest, right))
            .min(1 + edits(left, tail));
        if rest.first() == Some(&other) && tail.first() == Some(&first) {
            distance.min(1 + edits(&rest[1..], &tail[1..]))
        } else {
            distance
        }
    }

    #[test]
    fn fuzzy_search_matches_exhaustive_character_edits() {
        let alphabet = ['а', '?', '😀'];
        let mut queries = vec![String::new()];
        for len in 1..=4 {
            for mut code in 0..alphabet.len().pow(len) {
                queries.push(
                    (0..len)
                        .map(|_| {
                            let letter = alphabet[code % alphabet.len()];
                            code /= alphabet.len();
                            letter
                        })
                        .collect(),
                );
            }
        }
        queries.extend(
            ["éя", "яé", "猫", "а\u{301}", "a\0", "a\u{7f}", "ca", "abc"].map(String::from),
        );
        let keys: Vec<_> = queries.iter().step_by(2).cloned().collect();
        let mut map = word_map(&keys);
        map.verify_graph().unwrap();
        for indexed in [false, true] {
            if indexed {
                map.prepare_exact_index();
            }
            for query in &queries {
                let letters: Vec<_> = query.chars().collect();
                let distances: Vec<_> = keys
                    .iter()
                    .map(|key| {
                        let distance = edits(&letters, &key.chars().collect::<Vec<_>>());
                        (key.clone(), distance as u8)
                    })
                    .collect();
                for threshold in 0..=3 {
                    let mut actual = map.fuzzy_words(query, threshold);
                    let mut expected: Vec<_> = distances
                        .iter()
                        .filter(|(_, edits)| usize::from(*edits) <= threshold)
                        .cloned()
                        .collect();
                    expected.sort();
                    actual.sort();
                    assert_eq!(
                        actual, expected,
                        "{query:?}, {threshold}, indexed={indexed}"
                    );
                }
            }
        }
    }

    #[test]
    fn public_suggestions_use_characters_for_the_distance_limit() {
        let morph = crate::analyzer().unwrap();
        let options = crate::SuggestOptions {
            max_distance: Some(1),
            ..Default::default()
        };
        for (query, expected) in [
            ("к?т", "кот"),
            ("кни\u{301}га", "книга"),
            ("яблöко", "яблоко"),
        ] {
            let words = morph.suggest_with_options(query, options).unwrap();
            assert!(
                words.iter().any(|word| word == expected),
                "{query}: {words:?}"
            );
            let letters: Vec<_> = query.chars().collect();
            assert!(
                words
                    .iter()
                    .all(|word| edits(&letters, &word.chars().collect::<Vec<_>>()) <= 1)
            );
        }
    }
}
