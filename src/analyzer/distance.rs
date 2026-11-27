pub(super) fn levenshtein(left: &str, right: &str) -> usize {
    if !charge_distance(left, right) {
        return usize::MAX;
    }
    let right: Vec<char> = right.chars().collect();
    let width = right.len() + 1;
    let mut rows = vec![0; 2 * width];
    let (mut previous, mut row) = rows.split_at_mut(width);
    for (index, cell) in previous.iter_mut().enumerate() {
        *cell = index;
    }
    for (index, letter) in left.chars().enumerate() {
        row[0] = index + 1;
        for (column, &other) in right.iter().enumerate() {
            let substitute = previous[column] + usize::from(letter != other);
            let delete = previous[column + 1] + 1;
            let insert = row[column] + 1;
            row[column + 1] = substitute.min(delete).min(insert);
        }
        std::mem::swap(&mut previous, &mut row);
    }
    previous[right.len()]
}

pub(super) struct SuggestionRanker<'a> {
    query: &'a str,
    sorted_query: Vec<char>,
    letters: Vec<char>,
}

impl<'a> SuggestionRanker<'a> {
    pub(super) fn new(query: &'a str) -> Self {
        let mut sorted_query: Vec<char> = query.chars().collect();
        sorted_query.sort_unstable();
        Self {
            query,
            sorted_query,
            letters: Vec::new(),
        }
    }

    // Первая оценка уже вычислена при поиске. Вторая учитывает состав букв без их порядка.
    pub(super) fn rank(&mut self, word: &str, edits: u8) -> (u8, usize) {
        if !charge_distance(self.query, word) {
            return (edits, usize::MAX);
        }
        self.letters.clear();
        self.letters.extend(word.chars());
        self.letters.sort_unstable();
        (edits, letter_difference(&self.sorted_query, &self.letters))
    }
}

fn charge_distance(left: &str, right: &str) -> bool {
    crate::limits::charge(left.len().saturating_mul(right.len()).saturating_add(1))
}

// Обе последовательности отсортированы. Каждое лишнее вхождение буквы дает единицу.
fn letter_difference(sorted_query: &[char], sorted_candidate: &[char]) -> usize {
    let mut source = sorted_query.iter().peekable();
    let mut difference = 0;
    for letter in sorted_candidate {
        while source.peek().is_some_and(|&&value| value < *letter) {
            source.next();
            difference += 1;
        }
        if source.peek() == Some(&letter) {
            source.next();
        } else {
            difference += 1;
        }
    }
    difference + source.count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_counts_insertions_deletions_and_substitutions() {
        for (left, right, expected) in [
            ("", "слово", 5),
            ("стло", "стол", 2),
            ("кнгиах", "книга", 3),
            ("😀а", "а😀", 2),
        ] {
            assert_eq!(levenshtein(left, right), expected);
            assert_eq!(levenshtein(right, left), expected);
        }
    }

    #[test]
    fn suggestion_ranks_count_repeated_letters() {
        let mut ranker = SuggestionRanker::new("ааб");
        for (candidate, rank) in [
            ("аба", (1, 0)),
            ("а", (2, 2)),
            ("аабб", (1, 1)),
            ("", (3, 3)),
            ("😀аб", (1, 2)),
            ("ааб", (0, 0)),
        ] {
            assert_eq!(ranker.rank(candidate, rank.0), rank);
        }
    }
}
