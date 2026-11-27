//! Морфологический анализ и предсказание незнакомых слов.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use crate::analyzer::distance::SuggestionRanker;
use crate::analyzer::grammar::{Grammeme, GrammemeSet};
use crate::analyzer::parse::{Method, Parse, Source, Spelling};
use crate::analyzer::tag::Tag;
use crate::dict::key::WordKey;
use crate::dict::{Dictionary, NamesDb};
use crate::limits::LimitError;

mod hyphenated;
mod initialize_analyzer;
mod prediction;
mod tokens;

pub use initialize_analyzer::analyzer;

const MAX_DEPTH: usize = 3;
// Максимальное число правок при подборе исправлений. Для коротких слов порог по умолчанию ниже.
pub(crate) const MAX_SUGGEST_DISTANCE: usize = 3;

struct SpecialTags {
    latn: u16,
    pnct: u16,
    numb_intg: u16,
    numb_real: u16,
    romn: u16,
    unkn: u16,
    advb: u16,
    initials: [Vec<u16>; 3],
}

struct KnownPrefixes {
    by_first: HashMap<char, Vec<(usize, &'static str)>>,
    count: usize,
}

impl KnownPrefixes {
    fn from_rules() -> Self {
        let mut seen = HashSet::new();
        let mut prefixes: Vec<_> = crate::rules::ANALYZER_PREFIXES
            .rows(&["приставка"], 1)
            .map(|(_, columns)| columns[0])
            .filter(|&prefix| seen.insert(prefix))
            .collect();
        prefixes.sort_by_key(|prefix| std::cmp::Reverse(prefix.len()));

        let mut by_first = HashMap::<_, Vec<_>>::new();
        let count = prefixes.len();
        for (index, prefix) in prefixes.into_iter().enumerate() {
            let first = prefix.chars().next().expect("пустая приставка");
            by_first.entry(first).or_default().push((index, prefix));
        }
        Self { by_first, count }
    }

    fn with_same_first_char(&self, word: &str) -> &[(usize, &'static str)] {
        word.chars()
            .next()
            .and_then(|first| self.by_first.get(&first))
            .map_or(&[], Vec::as_slice)
    }
}

/// Морфологический анализатор со словарем и правилами разбора незнакомых слов.
pub struct Analyzer {
    dict: Dictionary,
    tags: Vec<Tag>,
    special: SpecialTags,
    known_prefixes: KnownPrefixes,
    names: NamesDb,
}

impl std::fmt::Debug for Analyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analyzer")
            .field("dict", &self.dict)
            .finish()
    }
}

impl Analyzer {
    pub(crate) fn names(&self) -> &NamesDb {
        &self.names
    }

    #[inline]
    pub(crate) fn dictionary(&self) -> &Dictionary {
        &self.dict
    }

    #[inline]
    pub(crate) fn tag_by_id(&self, id: u16) -> &Tag {
        &self.tags[id as usize]
    }

    pub(crate) fn parse_raw(&self, word: &str) -> Vec<Parse<'_>> {
        let mut out = Vec::new();
        if crate::limits::word(word) {
            let lower = lowercase(word);
            self.parse_normalized_into_raw(word, &lower, &mut out);
        }
        out
    }

    pub(crate) fn parse_dictionary_key_raw(&self, word: &str, key: &WordKey<'_>) -> Vec<Parse<'_>> {
        let mut out = Vec::new();
        if crate::limits::word(word) && crate::limits::charge(1) {
            self.parse_and_score(word, key, 0, &mut out);
        }
        out
    }

    pub(crate) fn word_is_known_raw(&self, word: &str) -> bool {
        let lower = lowercase(word);
        if crate::limits::word_too_long(&lower) || !crate::limits::charge(lower.len()) {
            return false;
        }
        self.dict.contains_word(&WordKey::new(&lower))
    }

    pub(crate) fn parse_normalized_raw(&self, lower: &str) -> Vec<Parse<'_>> {
        let mut out = Vec::new();
        // Часть ФИО уже в нижнем регистре. Если она слишком длинная, возвращаем разбор
        // с тегом UNKN, чтобы можно было разобрать остальные части.
        if crate::limits::charge(lower.len()) {
            self.parse_normalized_into_raw(lower, lower, &mut out);
        }
        out
    }

    fn parse_normalized_into_raw<'a>(&'a self, word: &str, lower: &str, out: &mut Vec<Parse<'a>>) {
        if crate::limits::word_too_long(lower) {
            self.unit_unknown(lower, out);
            return;
        }
        if crate::limits::charge(1) {
            self.parse_and_score(word, &WordKey::new(lower), 0, out);
        }
    }

    /// Подбирает словарные исправления и упорядочивает их по числу правок.
    /// При равном числе правок предпочтение получают слова с более близким составом букв.
    pub fn suggest(
        &self,
        word: &str,
        options: crate::SuggestOptions,
    ) -> Result<Vec<String>, LimitError> {
        crate::limits::Limits::default().run(|| {
            if !crate::limits::word(word) || options.limit == Some(0) {
                return Vec::new();
            }
            let lower = lowercase(word);
            if crate::limits::word_too_long(&lower) {
                return Vec::new();
            }
            let max_distance =
                options
                    .max_distance
                    .unwrap_or_else(|| match lower.chars().count() {
                        0..=4 => 1,
                        5..=8 => 2,
                        _ => MAX_SUGGEST_DISTANCE,
                    });
            let mut found = self.dict.fuzzy_raw(&lower, max_distance);
            found.retain(|(word, _)| {
                !self
                    .parse_raw(word)
                    .iter()
                    .any(|parse| self.dict.is_unwanted(parse.normal_form()))
            });
            let mut ranker = SuggestionRanker::new(&lower);
            let mut ranked: Vec<_> = found
                .into_iter()
                .map(|(word, distance)| (ranker.rank(&word, distance), word))
                .collect();
            ranked.sort_unstable();
            ranked.dedup();
            ranked
                .into_iter()
                .take(options.limit.unwrap_or(usize::MAX))
                .map(|(_, word)| word)
                .collect()
        })
    }

    fn sub_parse(&self, lower: &str, depth: usize) -> Vec<Parse<'_>> {
        let mut out = Vec::new();
        if crate::limits::charge(1) {
            self.parse_and_score(lower, &WordKey::new(lower), depth, &mut out);
        }
        out
    }

    fn parse_and_score<'a>(
        &'a self,
        word: &str,
        key: &WordKey<'_>,
        depth: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        self.parse_units(word, key, depth, out);
        self.estimate_scores(key, out);
    }

    fn parse_units<'a>(
        &'a self,
        word: &str,
        key: &WordKey<'_>,
        depth: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        let lower = key.text;
        let start = out.len();
        self.unit_dictionary(key, out);
        self.unit_initials(word, lower, out);
        if out.len() > start {
            return;
        }
        if self.unit_number(lower, out) || self.unit_punctuation(lower, out) {
            return;
        }
        self.unit_roman(lower, out);
        self.unit_latin(lower, out);
        if out.len() > start {
            return;
        }
        if !tokens::can_predict(lower) {
            self.unit_unknown(lower, out);
            return;
        }
        if depth < MAX_DEPTH {
            self.unit_hyphen_particle(lower, depth, out);
            if out.len() > start {
                return;
            }
            self.unit_hyphen_adverb(lower, depth, out);
            if out.len() > start {
                return;
            }
            self.unit_hyphenated(lower, depth, out);
            if out.len() > start {
                return;
            }
            self.unit_known_prefix(lower, depth, out);
            if out.len() > start {
                return;
            }
        }
        self.unit_unknown_prefix(lower, start, out);
        self.unit_known_suffix(lower, start, out);
        if out.len() > start {
            sort_by_score_descending(&mut out[start..]);
            return;
        }
        self.unit_unknown(lower, out);
    }

    fn estimate_scores(&self, key: &WordKey<'_>, parses: &mut [Parse<'_>]) {
        if parses.is_empty() {
            return;
        }

        let mut dictionary_parses = parses
            .iter()
            .filter(|parse| parse.method == Method::Dictionary)
            .peekable();
        let needs_spelling_probabilities = dictionary_parses.peek().is_none()
            || (key.has_ye && dictionary_parses.any(|parse| parse.word() != key.text));
        if needs_spelling_probabilities
            && let Some(probs) = self.dict.spelling_probabilities_raw(key)
        {
            let probs: Vec<(u16, u32)> = probs.collect();
            for parse in parses.iter_mut() {
                if !crate::limits::charge(probs.len() + 1) {
                    break;
                }
                parse.prob = probs
                    .iter()
                    .find(|&&(tag_id, _)| tag_id == parse.tag_id)
                    .map_or(0, |&(_, prob)| prob);
            }
        }
        if self.dict.has_probabilities() && parses.iter().any(|parse| parse.prob > 0) {
            for parse in parses.iter_mut() {
                parse.score = parse.prob as f64 / 1e6;
            }
            sort_by_score_descending(parses);
            return;
        }
        let total: f64 = parses.iter().map(|parse| parse.score).sum();
        if total > 0.0 {
            for parse in parses.iter_mut() {
                parse.score /= total;
            }
        }
        // У форм вроде "пили" без корпусных оценок сначала ставим прошедшее время (мн. ч.),
        // затем повелительное наклонение (ед. ч.). Это правило действует, если других разборов нет.
        if parses.len() > 1 && parses.iter().all(is_past_plural_or_singular_imperative) {
            parses.sort_by_key(|parse| parse.tag().contains(Grammeme::Impr));
        } else {
            sort_by_score_descending(parses);
        }
    }

    fn push_unique<'a>(out: &mut Vec<Parse<'a>>, start: usize, parse: Parse<'a>) {
        if !crate::limits::charge(out.len() - start + 1) || !crate::limits::result() {
            return;
        }
        let is_duplicate = out[start..].iter().any(|known| known.same_analysis(&parse));
        if !is_duplicate {
            out.push(parse);
        }
    }

    #[inline]
    fn push_fixed<'a>(
        &'a self,
        out: &mut Vec<Parse<'a>>,
        word: &str,
        tag_id: u16,
        score: f64,
        method: Method,
    ) {
        if crate::limits::result() {
            out.push(self.fixed(word, tag_id, score, method));
        }
    }

    fn fixed(
        &self,
        word: impl Into<Spelling>,
        tag_id: u16,
        score: f64,
        method: Method,
    ) -> Parse<'_> {
        Parse {
            morph: self,
            word: word.into(),
            tag_id,
            normal_form: OnceCell::new(),
            score,
            method,
            source: Source::Fixed,
            prob: 0,
        }
    }

    fn unit_dictionary<'a>(&'a self, key: &WordKey<'_>, out: &mut Vec<Parse<'a>>) {
        self.dict.lookup_word_groups(key, |fixed, entries| {
            let mut entries = entries.iter();
            if out.is_empty() {
                out.reserve_exact(entries.len());
            } else {
                out.reserve(entries.len());
            }
            let Some(last) = entries.next_back() else {
                return;
            };
            let word = match out.last() {
                Some(previous) if previous.word() == fixed => previous.word.clone(),
                _ => Spelling::from(fixed),
            };
            let mut push = |word, (para, form_index, prob)| {
                out.push(Parse {
                    morph: self,
                    word,
                    tag_id: self.dict.form_tag_id(para, form_index),
                    normal_form: OnceCell::new(),
                    score: 1.0,
                    method: Method::Dictionary,
                    source: Source::Dict {
                        para,
                        form_index,
                        prefix_len: 0,
                    },
                    prob,
                });
            };
            for entry in entries {
                push(word.clone(), entry);
            }
            push(word, last);
        });
    }
}

fn sort_by_score_descending(parses: &mut [Parse<'_>]) {
    parses.sort_by(|a, b| b.score.total_cmp(&a.score));
}

fn is_past_plural_or_singular_imperative(parse: &Parse<'_>) -> bool {
    const VERB: GrammemeSet = GrammemeSet::EMPTY.with(Grammeme::Verb);
    const PAST: GrammemeSet = VERB
        .with(Grammeme::Indc)
        .with(Grammeme::Past)
        .with(Grammeme::Plur);
    const IMPERATIVE: GrammemeSet = VERB.with(Grammeme::Impr).with(Grammeme::Sing);
    parse.method == Method::Dictionary
        && (parse.tag().contains_all(PAST) || parse.tag().contains_all(IMPERATIVE))
}

#[inline]
fn lowercase(word: &str) -> std::borrow::Cow<'_, str> {
    if word.chars().any(|ch| match ch {
        'а'..='я' | 'ё' => false,
        'А'..='Я' | 'Ё' => true,
        ch if ch.is_ascii() => ch.is_ascii_uppercase(),
        _ => {
            let mut lowercase = ch.to_lowercase();
            lowercase.next() != Some(ch) || lowercase.next().is_some()
        }
    }) {
        std::borrow::Cow::Owned(word.to_lowercase())
    } else {
        std::borrow::Cow::Borrowed(word)
    }
}
