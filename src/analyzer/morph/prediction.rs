use super::Analyzer;
use crate::analyzer::parse::{Method, Parse, Source, Spelling, cell};
use crate::dict::key::WordKey;

const MIN_REMAINDER_LEN: usize = 3;
const MAX_UNKNOWN_PREFIX_LEN: usize = 5;
const MAX_SUFFIX_LEN: usize = 5;
const MIN_SUFFIX_WORD_LEN: usize = 4;
const UNKNOWN_PREFIX_SCORE: f64 = 0.5;
const KNOWN_PREFIX_SCORE: f64 = 0.75;
const KNOWN_SUFFIX_SCORE: f64 = 0.5;

// Перебирает конечные фрагменты слова длиной до MAX_SUFFIX_LEN символов, от длинных к коротким.
// Каждый фрагмент возвращает вместе с предшествующей частью слова.
fn suffixes(word: &str) -> impl ExactSizeIterator<Item = (&str, &str)> + Clone {
    let mut starts = [0; MAX_SUFFIX_LEN];
    let mut count = 0;
    for (slot, (offset, _)) in starts.iter_mut().zip(word.char_indices().rev()) {
        *slot = offset;
        count += 1;
    }
    starts
        .into_iter()
        .take(count)
        .rev()
        .map(move |offset| word.split_at(offset))
}

struct SuffixCandidate {
    word: Spelling,
    tag_id: u16,
    para: u16,
    form_index: u16,
    frequency: u64,
}

impl SuffixCandidate {
    fn to_parse<'a>(&self, morph: &'a Analyzer, total_frequency: u64) -> Option<Parse<'a>> {
        let normal_form = morph
            .dict
            .normal_form(&self.word, self.para, self.form_index)?;
        Some(Parse {
            morph,
            word: self.word.clone(),
            tag_id: self.tag_id,
            normal_form: cell(normal_form),
            score: self.frequency as f64 / total_frequency as f64 * KNOWN_SUFFIX_SCORE,
            method: Method::KnownSuffix,
            source: Source::Dict {
                para: self.para,
                form_index: self.form_index,
                prefix_len: 0,
            },
            prob: 0,
        })
    }
}

impl Analyzer {
    pub(super) fn unit_known_prefix<'a>(
        &'a self,
        lower: &str,
        depth: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        let start = out.len();
        // Расходуем лимит так, как если бы перебирали весь список приставок.
        let mut charged = 0;
        for &(index, prefix) in self.known_prefixes.with_same_first_char(lower) {
            let Some(rest) = lower.strip_prefix(prefix) else {
                continue;
            };
            if !crate::limits::charge(index + 1 - charged) {
                return;
            }
            charged = index + 1;
            if rest.chars().nth(MIN_REMAINDER_LEN - 1).is_none() {
                continue;
            }
            for rest_parse in self.sub_parse(rest, depth + 1) {
                if let Some(parse) =
                    self.with_prefix(prefix, rest_parse, KNOWN_PREFIX_SCORE, Method::KnownPrefix)
                {
                    Self::push_unique(out, start, parse);
                }
            }
        }
        crate::limits::charge(self.known_prefixes.count - charged);
    }

    pub(super) fn unit_unknown_prefix<'a>(
        &'a self,
        lower: &str,
        start: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        // Чтобы выбрать длину приставки, достаточно посчитать символы в начале слова.
        let inspected = lower
            .chars()
            .take(MAX_UNKNOWN_PREFIX_LEN + MIN_REMAINDER_LEN)
            .count();
        let max_prefix_len = inspected.saturating_sub(MIN_REMAINDER_LEN);
        if max_prefix_len == 0 {
            return;
        }
        let mut rest_parses = Vec::new();
        for (prefix_len, (boundary, _)) in lower.char_indices().enumerate().skip(1) {
            if !crate::limits::charge(1) {
                return;
            }
            if prefix_len > max_prefix_len {
                break;
            }
            let (prefix, rest) = lower.split_at(boundary);
            self.unit_dictionary(&WordKey::new(rest), &mut rest_parses);
            for rest_parse in rest_parses.drain(..) {
                if let Some(parse) = self.with_prefix(
                    prefix,
                    rest_parse,
                    UNKNOWN_PREFIX_SCORE,
                    Method::UnknownPrefix,
                ) {
                    Self::push_unique(out, start, parse);
                }
            }
        }
    }

    fn with_prefix<'a>(
        &'a self,
        prefix: &str,
        rest_parse: Parse<'a>,
        multiplier: f64,
        method: Method,
    ) -> Option<Parse<'a>> {
        if !rest_parse.tag().is_productive() || rest_parse.tag().contains(crate::Grammeme::Unkn) {
            return None;
        }
        let word = format!("{prefix}{}", rest_parse.word()).into();
        let normal_form = cell(format!("{prefix}{}", rest_parse.normal_form()));
        let tag_id = rest_parse.tag_id;
        let score = rest_parse.score * multiplier;
        let source = match rest_parse.source {
            Source::Dict {
                para,
                form_index,
                prefix_len,
            } => Source::Dict {
                para,
                form_index,
                prefix_len: prefix_len + prefix.len(),
            },
            _ => Source::Prefixed {
                base: Box::new(rest_parse),
            },
        };
        Some(Parse {
            morph: self,
            word,
            tag_id,
            normal_form,
            score,
            method,
            source,
            prob: 0,
        })
    }

    pub(super) fn unit_known_suffix<'a>(
        &'a self,
        lower: &str,
        start: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        if !self.dict.has_prediction() {
            return;
        }
        let suffixes = suffixes(lower);
        if suffixes.len() < MIN_SUFFIX_WORD_LEN {
            return;
        }
        let mut candidates: Vec<SuffixCandidate> = Vec::new();
        let mut original_word = None;
        for prefix_class in 0..self.dict.prefix_count() as u16 {
            if !crate::limits::charge(1) {
                return;
            }
            let prefix = self.dict.prefix_str(prefix_class);
            if !lower.starts_with(prefix) {
                continue;
            }
            let class_start = candidates.len();
            let mut total_frequency = 1u64;
            for (stem, ending) in suffixes.clone() {
                self.dict.lookup_prediction_raw(
                    ending,
                    |fixed_suffix, entry_class, para, form_index, frequency| {
                        if u16::from(entry_class) != prefix_class {
                            return;
                        }
                        let tag_id = self.dict.form_tag_id(para, form_index);
                        if !self.tag_by_id(tag_id).is_productive() {
                            return;
                        }
                        // Частота записи входит в знаменатель, даже если такой разбор уже есть.
                        total_frequency = total_frequency.saturating_add(frequency);
                        if !crate::limits::charge(candidates.len() + 1) {
                            return;
                        }
                        if candidates.iter().any(|candidate| {
                            candidate.tag_id == tag_id
                                && candidate.para == para
                                && candidate.word.strip_prefix(stem) == Some(fixed_suffix)
                        }) {
                            return;
                        }
                        let word = if fixed_suffix == ending {
                            original_word
                                .get_or_insert_with(|| Spelling::from(lower))
                                .clone()
                        } else {
                            format!("{stem}{fixed_suffix}").into()
                        };
                        candidates.push(SuffixCandidate {
                            word,
                            tag_id,
                            para,
                            form_index,
                            frequency,
                        });
                    },
                );
                // Для каждого класса приставок берем самый длинный конечный фрагмент,
                // для которого в словаре есть продуктивная форма с ненулевой частотой.
                if total_frequency > 1 {
                    break;
                }
            }
            for candidate in &candidates[class_start..] {
                if let Some(parse) = candidate.to_parse(self, total_frequency) {
                    Self::push_unique(out, start, parse);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Grammeme as G;
    use crate::analyzer::test_support::{dictionary, selected};

    #[test]
    fn suffix_search_checks_each_length_once_from_longest_to_shortest() {
        for (word, expected) in [
            ("ёжик", &["ёжик", "жик", "ик", "к"][..]),
            ("домики", &["омики", "мики", "ики", "ки", "и"]),
        ] {
            let endings: Vec<_> = super::suffixes(word).map(|(_, ending)| ending).collect();
            assert_eq!(endings, expected);
        }
    }

    #[test]
    fn suffix_prediction_does_not_override_attested_stem_alternation() {
        use crate::Method;

        let morph = dictionary();
        let parses = morph.parse_raw("вжухйком");
        let predicted: Vec<_> = parses
            .iter()
            .filter(|parse| {
                parse.method() == Method::KnownSuffix
                    && parse
                        .tag()
                        .contains_all([G::Noun, G::Inan, G::Sing, G::Ablt].into_iter().collect())
            })
            .collect();
        assert_eq!(predicted.len(), 1, "{parses:?}");
        assert_eq!(predicted[0].normal_form(), "вжухйк");
        assert!(!predicted[0].is_known());
        assert_eq!(
            predicted[0]
                .inflect_set_raw([G::Nomn, G::Sing].into_iter().collect())
                .unwrap()
                .inflect_set_raw([G::Ablt, G::Sing].into_iter().collect())
                .unwrap()
                .word(),
            "вжухйком"
        );
        // В именительном падеже словарная часть получает беглую гласную, а вымышленная приставка сохраняется.
        for (word, lemma) in [
            ("вжухбуйком", "вжухбуёк"),
            ("трямпайком", "трямпаёк"),
            ("шмякрайком", "шмякраёк"),
        ] {
            let parse = selected(morph, word, lemma, &[G::Noun, G::Inan, G::Sing, G::Ablt]);
            assert_eq!(parse.method(), Method::UnknownPrefix);
            assert!(!parse.is_known());
            let normal = parse
                .inflect_set_raw([G::Nomn, G::Sing].into_iter().collect())
                .unwrap();
            assert_eq!(normal.word(), lemma);
            assert_eq!(
                normal
                    .inflect_set_raw([G::Ablt, G::Sing].into_iter().collect())
                    .unwrap()
                    .word(),
                word
            );
        }
    }
}
