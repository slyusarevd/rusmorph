// Ориентированный ациклический граф слов (DAWG) хранится в массиве 32-битных ячеек.
// Младший байт каждой ячейки хранит метку входящего перехода.
//
// Если старший бит равен 0, биты 8-30 задают базовый индекс для поиска дочерних ячеек.
// Если старший бит равен 1, биты 8-30 хранят значение ключа. Из такой ячейки переходов нет.
// Например, 0x8000_0962 - ячейка со старшим битом 1, значением ключа 9 и меткой 'b' (0x62).

pub(crate) const ROOT_INDEX: usize = 0;
const INCOMING_SYMBOL_BITS: u32 = 8;
const END_OF_WORD_SYMBOL: u8 = 0;
pub(crate) const MAX_KEY_BYTES: usize = 256;

const ELEMENT_SIZE: usize = size_of::<u32>();

const NO_CHILDREN_VALUE_FLAG: u32 = 1 << 31;
// Значения словаря занимают 23 бита, поэтому u32::MAX обозначает отсутствие значения.
const MISSING_VALUE: u32 = u32::MAX;
const MAX_KEY_COUNT: u32 = 1 << 24;
const ADDRESSABLE_CELLS: usize = (NO_CHILDREN_VALUE_FLAG >> INCOMING_SYMBOL_BITS) as usize;

pub(crate) const SYMBOLS_PER_BASE: usize = 1 << INCOMING_SYMBOL_BITS;
const PAIR_COUNT: usize = SYMBOLS_PER_BASE * SYMBOLS_PER_BASE;
const FIRST_KEY_SYMBOL: u8 = END_OF_WORD_SYMBOL + 1;

pub(crate) struct WordMap<D> {
    cells: D,
    exact: Option<ExactIndex>,
}

// Кешируем ячейки одно- и двухбайтовых префиксов, чтобы ускорить поиск.
// Если префикс сам является ключом, храним и его значение.
#[derive(Clone, Copy)]
struct Prefix {
    value: u32,
    raw: u32,
}

impl Prefix {
    const MISSING: Self = Self {
        value: MISSING_VALUE,
        raw: 0,
    };
}

enum LookupEnd {
    CachedValue(u32),
    Cell(usize),
}

struct ExactIndex {
    pairs: Box<[Prefix; PAIR_COUNT]>,
    singles: Box<[Prefix; SYMBOLS_PER_BASE]>,
    terminals: Box<[u64]>,
    values: Box<[u32]>,
    alphabet: Box<[u8]>,
}

impl ExactIndex {
    #[inline]
    fn pair(&self, first: u8, second: u8) -> Prefix {
        self.pairs[usize::from(u16::from_be_bytes([first, second]))]
    }

    #[inline]
    fn value_at(&self, index: usize) -> Option<u32> {
        let value = *self.values.get(index)?;
        (value != MISSING_VALUE).then_some(value)
    }
}

impl<D: AsRef<[u8]>> WordMap<D> {
    pub(crate) fn from_bytes(bytes: D) -> Option<WordMap<D>> {
        let (cells, extra_bytes) = bytes.as_ref().as_chunks::<ELEMENT_SIZE>();
        (!cells.is_empty() && extra_bytes.is_empty()).then_some(WordMap {
            cells: bytes,
            exact: None,
        })
    }

    pub(crate) fn values_are_valid(&self, is_valid: impl Fn(u32) -> bool) -> bool {
        let (cells, _) = self.cells.as_ref().as_chunks::<ELEMENT_SIZE>();
        cells.iter().all(|&raw| {
            parse_cell(u32::from_le_bytes(raw))
                .value()
                .is_none_or(&is_valid)
        })
    }

    pub(crate) fn verify_graph(&self) -> Result<(), &'static str> {
        let root = parse_cell(self.read_cell(ROOT_INDEX).ok_or("нет корневой ячейки")?);
        if root.incoming_symbol != END_OF_WORD_SYMBOL {
            return Err("у корня ненулевой входящий символ");
        }
        let Some(root_base) = root.children_base() else {
            return Ok(());
        };
        // XOR базового индекса с байтом перехода меняет лишь младшие восемь битов.
        // Поэтому дочерняя ячейка остается в том же блоке из 256 ячеек.
        let (cells, _) = self.cells.as_ref().as_chunks::<ELEMENT_SIZE>();
        let base_limit = cells.len().next_multiple_of(SYMBOLS_PER_BASE);
        // first[base] задает метку первого перехода из узла, next[index] - метку
        // следующего перехода из того же узла. Ноль обозначает конец списка.
        let mut first = vec![0; base_limit];
        let mut next = vec![0; cells.len()];
        for (index, raw) in cells.iter().enumerate() {
            let label = raw[0];
            if label != END_OF_WORD_SYMBOL {
                let owner = index ^ usize::from(label);
                next[index] = first[owner];
                first[owner] = label;
            }
        }
        let mut bases = vec![BaseState::Unvisited; base_limit];
        let whole_graph = self.verify_base(root_base as usize, &first, &next, &mut bases, 0)?;
        // Если граф состоит только из корня, в нем может не быть ключей.
        // Для графа из нескольких ячеек ожидаем хотя бы один достижимый ключ.
        let is_lone_root_cell = cells.len() == 1;
        if whole_graph.key_count == 0 && !is_lone_root_cell {
            return Err("у корня нет детей");
        }
        if usize::from(whole_graph.longest_key) > MAX_KEY_BYTES {
            return Err("ключ длиннее предела обхода");
        }
        Ok(())
    }

    fn verify_base(
        &self,
        base: usize,
        first: &[u8],
        next: &[u8],
        bases: &mut [BaseState],
        depth: usize,
    ) -> Result<BaseSummary, &'static str> {
        if depth > MAX_KEY_BYTES {
            return Err("ключ длиннее предела обхода");
        }
        match bases.get(base) {
            None => return Err("база переходов за концом массива"),
            Some(BaseState::InProgress) => return Err("цикл переходов"),
            Some(BaseState::Done(summary)) => return Ok(*summary),
            Some(BaseState::Unvisited) => {}
        }
        // Несколько префиксов могут вести в одну базу. Сохраняем число ключей
        // и длину самого длинного суффикса, чтобы не обходить ее повторно.
        bases[base] = BaseState::InProgress;
        let mut summary = BaseSummary {
            key_count: 0,
            longest_key: 0,
        };
        if let Some((_, end)) = self.step_to_child(base as u32, END_OF_WORD_SYMBOL) {
            if parse_cell(end).has_children {
                return Err("за маркером конца ключа есть переходы");
            }
            summary.key_count = 1;
        }
        let mut symbol = first[base];
        while symbol != END_OF_WORD_SYMBOL {
            let index = base ^ usize::from(symbol);
            let child = parse_cell(self.read_cell(index).ok_or("нет дочерней ячейки")?);
            if let Some(child_base) = child.children_base() {
                let tail = self.verify_base(child_base as usize, first, next, bases, depth + 1)?;
                if tail.key_count == 0 {
                    return Err("база переходов без дочерних элементов");
                }
                summary.key_count += tail.key_count;
                summary.longest_key = summary.longest_key.max(tail.longest_key + 1);
            } else {
                summary.key_count += 1;
                summary.longest_key = summary.longest_key.max(1);
            }
            if summary.key_count > MAX_KEY_COUNT {
                return Err("слишком много ключей");
            }
            if usize::from(summary.longest_key) > MAX_KEY_BYTES {
                return Err("ключ длиннее предела обхода");
            }
            symbol = next[index];
        }
        bases[base] = BaseState::Done(summary);
        Ok(summary)
    }

    pub(crate) fn prepare_exact_index(&mut self) {
        let (cells, _) = self.cells.as_ref().as_chunks::<ELEMENT_SIZE>();
        let mut pairs = vec![Prefix::MISSING; PAIR_COUNT];
        let mut singles = Box::new([Prefix::MISSING; SYMBOLS_PER_BASE]);
        self.index_prefixes(&mut singles, &mut pairs);
        let mut terminals = vec![0; cells.len().div_ceil(u64::BITS as usize)];
        let mut values = Vec::with_capacity(cells.len());
        let mut used_symbols = [false; SYMBOLS_PER_BASE];
        for (index, &bytes) in cells.iter().enumerate() {
            used_symbols[usize::from(bytes[0])] = true;
            let raw = u32::from_le_bytes(bytes);
            let value = self.raw_value(index, raw);
            if value.is_some() {
                terminals[index / 64] |= 1u64 << (index % 64);
            }
            values.push(value.unwrap_or(MISSING_VALUE));
        }
        self.exact = Some(ExactIndex {
            pairs: pairs
                .into_boxed_slice()
                .try_into()
                .ok()
                .expect("таблица содержит по записи для каждой пары байтов"),
            singles,
            terminals: terminals.into_boxed_slice(),
            values: values.into_boxed_slice(),
            alphabet: (FIRST_KEY_SYMBOL..=u8::MAX)
                .filter(|&symbol| used_symbols[usize::from(symbol)])
                .collect(),
        });
    }

    fn index_prefixes(&self, singles: &mut [Prefix; SYMBOLS_PER_BASE], pairs: &mut [Prefix]) {
        let Some(root) = self
            .read_cell(ROOT_INDEX)
            .and_then(|raw| parse_cell(raw).children_base())
        else {
            return;
        };
        let prefix = |base, symbol| {
            let (index, raw) = self.step_to_child(base, symbol)?;
            Some(Prefix {
                raw,
                value: self.raw_value(index, raw).unwrap_or(MISSING_VALUE),
            })
        };
        for (first, row) in pairs.chunks_exact_mut(SYMBOLS_PER_BASE).enumerate() {
            let Some(single) = prefix(root, first as u8) else {
                continue;
            };
            singles[first] = single;
            let Some(base) = parse_cell(single.raw).children_base() else {
                continue;
            };
            for (second, slot) in row.iter_mut().enumerate() {
                if let Some(pair) = prefix(base, second as u8) {
                    *slot = pair;
                }
            }
        }
    }

    #[inline]
    pub(crate) fn get(&self, key: &[u8]) -> Option<u32> {
        if !crate::limits::charge(key.len() + 1) {
            return None;
        }
        self.get_core(key)
    }

    #[inline(always)]
    pub(crate) fn get_core(&self, key: &[u8]) -> Option<u32> {
        if let Some(exact) = &self.exact {
            return match self.indexed_end(exact, key)? {
                LookupEnd::CachedValue(value) => (value != MISSING_VALUE).then_some(value),
                LookupEnd::Cell(end) => exact.value_at(end),
            };
        }
        let (end, raw) = self.follow_cells(ROOT_INDEX, key)?;
        self.raw_value(end, raw)
    }

    #[inline]
    pub(crate) fn contains(&self, key: &[u8]) -> bool {
        crate::limits::charge(key.len() + 1) && self.contains_core(key)
    }

    #[inline(always)]
    pub(crate) fn contains_core(&self, key: &[u8]) -> bool {
        if let Some(exact) = &self.exact {
            return match self.indexed_end(exact, key) {
                Some(LookupEnd::CachedValue(value)) => value != MISSING_VALUE,
                Some(LookupEnd::Cell(end)) => exact
                    .terminals
                    .get(end / 64)
                    .is_some_and(|bits| bits & (1u64 << (end % 64)) != 0),
                None => false,
            };
        }
        let Some((end, raw)) = self.follow_cells(ROOT_INDEX, key) else {
            return false;
        };
        self.raw_value(end, raw).is_some()
    }

    #[inline]
    fn indexed_end(&self, exact: &ExactIndex, key: &[u8]) -> Option<LookupEnd> {
        let prefix = match key {
            [first, second, tail @ ..] => {
                let prefix = exact.pair(*first, *second);
                if !tail.is_empty() {
                    if prefix.raw == 0 {
                        return None;
                    }
                    // Хвост непустой, поэтому первый переход вычислит индекс из prefix.raw.
                    let (end, _) = self.follow_tail(0, prefix.raw, tail)?;
                    return Some(LookupEnd::Cell(end));
                }
                prefix
            }
            [first] => exact.singles[usize::from(*first)],
            [] => return exact.value_at(ROOT_INDEX).map(LookupEnd::CachedValue),
        };
        Some(LookupEnd::CachedValue(prefix.value))
    }

    #[inline]
    pub(crate) fn follow(&self, start: usize, key: &[u8]) -> Option<usize> {
        if !crate::limits::charge(key.len() + 1) {
            return None;
        }
        self.follow_cells(start, key).map(|(end, _)| end)
    }

    #[inline]
    fn follow_cells(&self, start: usize, key: &[u8]) -> Option<(usize, u32)> {
        let (cells, _) = self.cells.as_ref().as_chunks::<ELEMENT_SIZE>();
        let (index, raw, rest) = if start == ROOT_INDEX
            && let [first, second, rest @ ..] = key
            && let Some(exact) = &self.exact
        {
            let raw = exact.pair(*first, *second).raw;
            if raw == 0 {
                return None;
            }
            let base = exact.singles[usize::from(*first)].raw >> INCOMING_SYMBOL_BITS;
            let index = (base ^ u32::from(*second)) as usize;
            (index, raw, rest)
        } else {
            (start, u32::from_le_bytes(*cells.get(start)?), key)
        };
        self.follow_tail(index, raw, rest)
    }

    #[inline]
    fn follow_tail(&self, mut index: usize, mut raw: u32, rest: &[u8]) -> Option<(usize, u32)> {
        let (cells, _) = self.cells.as_ref().as_chunks::<ELEMENT_SIZE>();
        // У ячейки со значением ключа после сдвига остается установленным бит 23.
        // XOR с байтом перехода его не меняет, поэтому индекс выходит за пределы среза.
        let cells = &cells[..cells.len().min(ADDRESSABLE_CELLS)];
        for &symbol in rest {
            index = ((raw >> INCOMING_SYMBOL_BITS) ^ u32::from(symbol)) as usize;
            raw = u32::from_le_bytes(*cells.get(index)?);
            if raw as u8 != symbol || raw == 0 {
                return None;
            }
        }
        Some((index, raw))
    }

    pub(crate) fn child(&self, parent_index: usize, symbol: u8) -> Option<usize> {
        self.follow(parent_index, &[symbol])
    }

    pub(crate) fn key_value_at(&self, element_index: usize) -> Option<u32> {
        if let Some(exact) = &self.exact {
            return exact.value_at(element_index);
        }
        self.raw_value(element_index, self.read_cell(element_index)?)
    }

    #[inline]
    fn raw_value(&self, index: usize, raw: u32) -> Option<u32> {
        // Ячейка с нулевым содержимым не хранит значения. Вне корня она считается свободной.
        if raw == 0 {
            return None;
        }
        let terminal = if raw & NO_CHILDREN_VALUE_FLAG != 0 {
            // Вне корня нулевой байт перехода отмечает ячейку со значением ключа родителя.
            // В корне значение относится к пустому ключу.
            if raw as u8 == END_OF_WORD_SYMBOL && index != ROOT_INDEX {
                return None;
            }
            raw
        } else {
            let end = self.read_cell((raw >> INCOMING_SYMBOL_BITS) as usize)?;
            if end & (NO_CHILDREN_VALUE_FLAG | 0xff) != NO_CHILDREN_VALUE_FLAG {
                return None;
            }
            end
        };
        Some((terminal & !NO_CHILDREN_VALUE_FLAG) >> INCOMING_SYMBOL_BITS)
    }

    pub(crate) fn children(&self, element_index: usize) -> impl Iterator<Item = (u8, usize)> + '_ {
        let children_base = self
            .read_cell(element_index)
            .and_then(|raw| parse_cell(raw).children_base());
        children_base.into_iter().flat_map(move |base| {
            let alphabet = self.exact.as_ref().map(|index| index.alphabet.as_ref());
            let len = alphabet.map_or(u8::MAX as usize, <[u8]>::len);
            (0..len).filter_map(move |i| {
                let symbol = alphabet.map_or_else(|| (i + 1) as u8, |labels| labels[i]);
                let (index, _) = self.step_to_child(base, symbol)?;
                Some((symbol, index))
            })
        })
    }

    fn read_cell(&self, element_index: usize) -> Option<u32> {
        let (cells, _) = self.cells.as_ref().as_chunks::<ELEMENT_SIZE>();
        Some(u32::from_le_bytes(*cells.get(element_index)?))
    }

    fn step_to_child(&self, children_base: u32, symbol: u8) -> Option<(usize, u32)> {
        let child_index = (children_base ^ symbol as u32) as usize;
        let raw = self.read_cell(child_index)?;
        (raw != 0 && raw as u8 == symbol).then_some((child_index, raw))
    }
}

struct Cell {
    has_children: bool,
    number: u32,
    incoming_symbol: u8,
}

impl Cell {
    fn children_base(&self) -> Option<u32> {
        self.has_children.then_some(self.number)
    }

    fn value(&self) -> Option<u32> {
        (!self.has_children).then_some(self.number)
    }
}

fn parse_cell(raw: u32) -> Cell {
    Cell {
        has_children: raw & NO_CHILDREN_VALUE_FLAG == 0,
        number: (raw & !NO_CHILDREN_VALUE_FLAG) >> INCOMING_SYMBOL_BITS,
        incoming_symbol: raw as u8,
    }
}

#[derive(Clone, Copy)]
struct BaseSummary {
    key_count: u32,
    longest_key: u16,
}

#[derive(Clone, Copy)]
enum BaseState {
    Unvisited,
    InProgress,
    Done(BaseSummary),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        // Значения ключей a, ab и b равны 7, 9 и 11. Ключ a также служит префиксом ab.
        let mut cells = vec![0u32; 768];
        cells[0] = 256 << 8;
        cells[256 ^ b'a' as usize] = (512 << 8) | b'a' as u32;
        cells[512] = NO_CHILDREN_VALUE_FLAG | (7 << 8);
        cells[512 ^ b'b' as usize] = NO_CHILDREN_VALUE_FLAG | (9 << 8) | b'b' as u32;
        cells[256 ^ b'b' as usize] = NO_CHILDREN_VALUE_FLAG | (11 << 8) | b'b' as u32;
        cells.into_iter().flat_map(u32::to_le_bytes).collect()
    }

    #[test]
    fn prefix_keys_retain_their_own_values() {
        let map = WordMap::from_bytes(fixture()).unwrap();
        map.verify_graph().unwrap();
        for (key, value) in [(b"a".as_slice(), 7), (b"ab", 9), (b"b", 11)] {
            assert_eq!(map.get(key), Some(value));
        }
        assert_eq!(map.get(b""), None);
        assert_eq!(map.get(b"a\0"), None);
        assert_eq!(map.get(b"ba"), None);
    }

    #[test]
    fn rejects_truncated_and_cyclic_graphs() {
        assert!(WordMap::from_bytes(Vec::<u8>::new()).is_none());
        assert!(WordMap::from_bytes(vec![0; 3]).is_none());
        let mut cycle = fixture();
        let at = (256 ^ b'a' as usize) * 4;
        cycle[at..at + 4].copy_from_slice(&((256u32 << 8) | b'a' as u32).to_le_bytes());
        assert!(WordMap::from_bytes(cycle).unwrap().verify_graph().is_err());
        let outside = (0x7fffff00u32).to_le_bytes();
        assert!(
            WordMap::from_bytes(outside)
                .unwrap()
                .verify_graph()
                .is_err()
        );
    }

    #[test]
    fn prepared_index_preserves_prefixes_terminals_and_general_bytes() {
        let max_value = !NO_CHILDREN_VALUE_FLAG >> INCOMING_SYMBOL_BITS;
        let mut cells = vec![0u32; 712];
        cells[0] = 256 << 8;
        cells[256] = NO_CHILDREN_VALUE_FLAG | (22 << 8);
        cells[256 ^ 39] = (512 << 8) | 39;
        cells[512] = NO_CHILDREN_VALUE_FLAG | (7 << 8);
        cells[512 ^ 71] = (700 << 8) | 71;
        cells[700] = NO_CHILDREN_VALUE_FLAG;
        cells[700 ^ 39] = (672 << 8) | 39;
        cells[672] = NO_CHILDREN_VALUE_FLAG | (4 << 8);
        cells[672 ^ 39] = NO_CHILDREN_VALUE_FLAG | (8 << 8) | 39;
        cells[700 ^ 255] = NO_CHILDREN_VALUE_FLAG | (9 << 8) | 255;
        // Базовый индекс 760 выходит за границы массива из 712 ячеек,
        // но индекс дочерней ячейки 760 XOR 255 = 519 находится внутри массива.
        cells[256 ^ 70] = (760 << 8) | 70;
        cells[760 ^ 255] = NO_CHILDREN_VALUE_FLAG | (max_value << INCOMING_SYMBOL_BITS) | 255;
        cells[256 ^ 255] = (640 << 8) | 255;
        cells[640 ^ 200] = NO_CHILDREN_VALUE_FLAG | (17 << 8) | 200;

        let bytes: Vec<_> = cells.into_iter().flat_map(u32::to_le_bytes).collect();
        let mut map = WordMap::from_bytes(bytes).unwrap();
        map.verify_graph().unwrap();
        let plain = WordMap::from_bytes(map.cells.clone()).unwrap();
        map.prepare_exact_index();
        let check_exact = |key: &[u8]| {
            let expected = plain.get_core(key);
            assert_eq!(map.get_core(key), expected, "{key:?}");
            assert_eq!(map.contains_core(key), expected.is_some(), "{key:?}");
        };
        check_exact(&[]);
        for first in u8::MIN..=u8::MAX {
            check_exact(&[first]);
            check_exact(&[first, 71, 39]);
            check_exact(&[39, first, 39]);
            check_exact(&[39, 71, first]);
            for second in u8::MIN..=u8::MAX {
                let key = [first, second];
                check_exact(&key);
                assert_eq!(map.follow(ROOT_INDEX, &key), plain.follow(ROOT_INDEX, &key));
            }
        }
        assert_eq!(map.key_value_at(usize::MAX), None);
        for (key, expected) in [
            (&[][..], Some(22)),
            (&[39], Some(7)),
            (&[39, 71], Some(0)),
            (&[39, 71, 39], Some(4)),
            (&[39, 71, 39, 39], Some(8)),
            (&[39, 71, 255], Some(9)),
            (&[70, 255], Some(max_value)),
            (&[255, 200], Some(17)),
            (&[70], None),
            (&[0], None),
            (&[39, 0], None),
            (&[39, 71, 0], None),
            (&[70, 255, 39], None),
            (&[71, 39], None),
        ] {
            assert_eq!(map.get(key), expected, "{key:?}");
            assert_eq!(map.contains(key), expected.is_some(), "{key:?}");
            let end = map.follow(ROOT_INDEX, key);
            assert_eq!(end.and_then(|at| map.key_value_at(at)), expected);
            for split in 0..=key.len() {
                let prefix = map.follow(ROOT_INDEX, &key[..split]);
                assert_eq!(prefix.and_then(|at| map.follow(at, &key[split..])), end);
            }
        }

        let limits = crate::limits::Limits {
            max_work: 3,
            max_results: 0,
        };
        assert_eq!(limits.run(|| map.contains(&[39, 71])), Ok(true));
        let exhausted = crate::limits::Limits {
            max_work: 2,
            ..limits
        };
        assert_eq!(
            exhausted.run(|| map.get(&[39, 71])),
            Err(crate::limits::LimitError::WorkLimitExceeded)
        );
        assert_eq!(
            exhausted.run(|| map.contains(&[39, 71])),
            Err(crate::limits::LimitError::WorkLimitExceeded)
        );
    }

    #[test]
    fn unused_cells_do_not_inherit_the_value_of_an_empty_key() {
        let cells = [NO_CHILDREN_VALUE_FLAG | (7 << INCOMING_SYMBOL_BITS), 0];
        let bytes: Vec<_> = cells.into_iter().flat_map(u32::to_le_bytes).collect();
        let mut map = WordMap::from_bytes(bytes).unwrap();
        map.verify_graph().unwrap();
        let check = |map: &WordMap<Vec<u8>>| {
            assert_eq!(map.key_value_at(ROOT_INDEX), Some(7));
            assert_eq!(map.key_value_at(1), None);
        };
        check(&map);
        map.prepare_exact_index();
        check(&map);
    }

    #[test]
    fn leaf_never_follows_a_byte_into_unused_trailing_cells() {
        let mut bytes = vec![0u8; (ADDRESSABLE_CELLS + 2) * ELEMENT_SIZE];
        bytes[..ELEMENT_SIZE].copy_from_slice(&NO_CHILDREN_VALUE_FLAG.to_le_bytes());
        let offset = (ADDRESSABLE_CELLS ^ 1) * ELEMENT_SIZE;
        bytes[offset..offset + ELEMENT_SIZE]
            .copy_from_slice(&(NO_CHILDREN_VALUE_FLAG | 1).to_le_bytes());
        let map = WordMap::from_bytes(bytes).unwrap();
        assert_eq!(map.get_core(&[]), Some(0));
        assert_eq!(map.get_core(&[1]), None);
        assert!(!map.contains_core(&[1]));
    }

    #[test]
    fn sparse_validation_checks_shared_suffix_count_and_depth() {
        for (depth, width, valid) in [
            (256, 1, true),
            (257, 1, false),
            (24, 2, true),
            (25, 2, false),
        ] {
            let mut cells = vec![0u32; (depth + 1) * SYMBOLS_PER_BASE];
            cells[ROOT_INDEX] = (SYMBOLS_PER_BASE as u32) << INCOMING_SYMBOL_BITS;
            for level in 1..=depth {
                let base = level * SYMBOLS_PER_BASE;
                for label in 1..=width {
                    cells[base ^ label] = label as u32
                        | if level == depth {
                            NO_CHILDREN_VALUE_FLAG
                        } else {
                            ((base + SYMBOLS_PER_BASE) as u32) << INCOMING_SYMBOL_BITS
                        };
                }
            }
            let bytes: Vec<_> = cells.into_iter().flat_map(u32::to_le_bytes).collect();
            assert_eq!(
                WordMap::from_bytes(bytes).unwrap().verify_graph().is_ok(),
                valid
            );
        }
    }
}
