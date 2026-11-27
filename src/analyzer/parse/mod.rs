//! Результат разбора слова и операции над выбранной лексемой.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::fmt;
use std::sync::Arc;

use crate::analyzer::Analyzer;
use crate::analyzer::grammar::Grammeme;
use crate::analyzer::tag::Tag;

mod forms;
mod spelling;
pub(crate) use forms::Inflector;
pub(super) use spelling::Spelling;

#[inline]
pub(super) fn cell(text: impl Into<Arc<str>>) -> OnceCell<Arc<str>> {
    OnceCell::from(text.into())
}

/// Способ, которым анализатор получил разбор слова, например поиск в словаре или разбор по суффиксу.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Method {
    /// Словарный разбор.
    Dictionary,
    /// Разбор оставшейся части слова после отделения известной приставки.
    KnownPrefix,
    /// Начало слова принято за приставку, оставшаяся часть найдена в словаре.
    UnknownPrefix,
    /// Разбор по словарной статистике сочетаний букв в конце слова.
    KnownSuffix,
    /// Разбор частей составного слова, соединенных дефисом.
    Hyphenated,
    /// Разбор слова с частицей, написанной через дефис.
    HyphenParticle,
    /// Разбор наречия с приставкой "по-".
    HyphenAdverb,
    /// Разбор инициала.
    Initials,
    /// Разбор числа.
    Number,
    /// Разбор пунктуации.
    Punctuation,
    /// Разбор римского числа.
    Roman,
    /// Разбор записи латиницей.
    Latin,
    /// Анализатору не удалось определить грамматические признаки слова.
    Unknown,
}

#[derive(Clone)]
pub(super) enum Source<'a> {
    // По индексам парадигмы и текущей формы строятся остальные словоформы.
    // Длина добавленной приставки хранится в байтах.
    Dict {
        para: u16,
        form_index: u16,
        prefix_len: usize,
    },
    Hyphenated {
        left: Box<Parse<'a>>,
        right: Box<Parse<'a>>,
        left_fixed: bool,
    },
    Particle {
        base: Box<Parse<'a>>,
    },
    Prefixed {
        base: Box<Parse<'a>>,
    },
    Initials {
        tags: &'a [u16],
    },
    Fixed,
}

/// Один из возможных разборов слова с его начальной формой и грамматическими признаками.
///
/// [`MorphAnalyzer::parse`](crate::MorphAnalyzer::parse) может вернуть несколько разборов.
/// Например, "стали" может быть формой глагола "стать" или существительного "сталь".
/// Выберите разбор по [начальной форме](Self::normal_form) и [грамматическим признакам](Self::tag).
/// Дальнейшие операции с `Parse` относятся к выбранному разбору.
#[derive(Clone)]
pub struct Parse<'a> {
    pub(super) morph: &'a Analyzer,
    pub(super) word: Spelling,
    pub(super) tag_id: u16,
    pub(super) normal_form: OnceCell<Arc<str>>,
    pub(super) score: f64,
    pub(super) method: Method,
    pub(super) source: Source<'a>,
    // Корпусная оценка исходного разбора в миллионных долях.
    pub(super) prob: u32,
}

impl<'a> Parse<'a> {
    /// Оценка варианта разбора без учета смысла предложения.
    /// Варианты с более высокой оценкой обычно идут первыми.
    pub fn score(&self) -> f64 {
        self.score
    }

    /// Способ получения исходного разбора
    pub fn method(&self) -> Method {
        self.method
    }

    // Словарную парадигму с одной формой считаем неизменяемой даже без граммемы Fixd.
    pub(super) fn is_invariable(&self) -> bool {
        if self.tag().contains(Grammeme::Fixd) {
            return true;
        }
        match &self.source {
            Source::Dict { para, .. } => self.morph.dictionary().paradigm(*para).len() == 1,
            _ => false,
        }
    }

    pub(super) fn hyphenated_tag(left: &Self, right: &Self, left_fixed: bool) -> u16 {
        if left_fixed || left.is_invariable() {
            right.tag_id
        } else {
            left.tag_id
        }
    }

    pub(super) fn same_analysis(&self, other: &Self) -> bool {
        if self.word() != other.word()
            || self.tag_id != other.tag_id
            || self.normal_form() != other.normal_form()
        {
            return false;
        }
        match (&self.source, &other.source) {
            (
                Source::Dict {
                    para,
                    form_index,
                    prefix_len,
                },
                Source::Dict {
                    para: other_para,
                    form_index: other_form,
                    prefix_len: other_prefix,
                },
            ) => {
                (para, form_index, prefix_len) == (other_para, other_form, other_prefix)
                    || self.same_dict_lexeme(other)
            }
            (
                Source::Hyphenated {
                    left,
                    right,
                    left_fixed,
                },
                Source::Hyphenated {
                    left: other_left,
                    right: other_right,
                    left_fixed: other_fixed,
                },
            ) => {
                left_fixed == other_fixed
                    && left.same_analysis(other_left)
                    && right.same_analysis(other_right)
            }
            (Source::Particle { base }, Source::Particle { base: other_base })
            | (Source::Prefixed { base }, Source::Prefixed { base: other_base }) => {
                base.word.len() == other_base.word.len() && base.same_analysis(other_base)
            }
            (Source::Initials { tags }, Source::Initials { tags: other_tags }) => {
                tags == other_tags
            }
            (Source::Fixed, Source::Fixed) => true,
            _ => false,
        }
    }

    // Разные парадигмы могут давать одинаковые словоформы. Сравниваем их теги
    // и полные написания, даже если границы приставки, основы и окончания различаются.
    fn same_dict_lexeme(&self, other: &Self) -> bool {
        fn parts<'p>(
            parse: &'p Parse<'_>,
        ) -> Option<(&'p str, &'p str, crate::dict::Paradigm<'p>)> {
            let Source::Dict {
                para,
                form_index,
                prefix_len,
            } = parse.source
            else {
                return None;
            };
            let (head, body) = parse.word.split_at(prefix_len);
            let dict = parse.morph.dictionary();
            Some((
                head,
                dict.stem(body, para, form_index)?,
                dict.paradigm(para),
            ))
        }
        if !crate::limits::charge(self.word.len() + other.word.len() + 1) {
            return false;
        }
        let (Some((head, stem, paradigm)), Some((other_head, other_stem, other_paradigm))) =
            (parts(self), parts(other))
        else {
            return false;
        };
        if paradigm.len() != other_paradigm.len() {
            return false;
        }
        paradigm
            .forms()
            .zip(other_paradigm.forms())
            .all(|(form, other_form)| {
                let left = [head, form.prefix, stem, form.suffix];
                let right = [other_head, other_form.prefix, other_stem, other_form.suffix];
                crate::limits::charge(1 + left.iter().chain(&right).map(|s| s.len()).sum::<usize>())
                    && form.tag_id == other_form.tag_id
                    && left
                        .into_iter()
                        .flat_map(str::bytes)
                        .eq(right.into_iter().flat_map(str::bytes))
            })
    }

    /// Возвращает словоформу в нижнем регистре.
    #[inline]
    pub fn word(&self) -> &str {
        &self.word
    }

    /// Грамматические признаки этой формы, например часть речи, число и падеж.
    #[inline]
    pub fn tag(&self) -> &'a Tag {
        self.morph.tag_by_id(self.tag_id)
    }

    /// Возвращает начальную форму слова, например "играть" для "играли".
    #[inline]
    pub fn normal_form(&self) -> &str {
        if let Some(stored) = self.normal_form.get() {
            return stored;
        }
        match self.source {
            Source::Dict { form_index, .. } if form_index != 0 => self.normal_form_arc(),
            _ => &self.word,
        }
    }

    fn normal_form_arc(&self) -> &Arc<str> {
        self.normal_form.get_or_init(|| {
            self.dictionary_normal_form()
                .map_or_else(|| self.word.to_arc(), Arc::from)
        })
    }

    // Для списка лемм вычисляем строку без записи в кеш разбора.
    pub(crate) fn normal_form_text(&self) -> Cow<'_, str> {
        if let Some(stored) = self.normal_form.get() {
            return Cow::Borrowed(stored);
        }
        self.dictionary_normal_form()
            .map_or(Cow::Borrowed(&self.word), Cow::Owned)
    }

    fn dictionary_normal_form(&self) -> Option<String> {
        let Source::Dict {
            para,
            form_index,
            prefix_len,
        } = self.source
        else {
            return None;
        };
        if form_index == 0 {
            return None;
        }
        let (head, body) = self.word.split_at(prefix_len);
        let normal = self
            .morph
            .dictionary()
            .normal_form(body, para, form_index)?;
        if head.is_empty() {
            Some(normal)
        } else {
            Some(format!("{head}{normal}"))
        }
    }

    /// Проверяет, получен ли разбор непосредственно из словаря.
    pub fn is_known(&self) -> bool {
        self.method == Method::Dictionary
    }
}

impl fmt::Debug for Parse<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Parse(word={:?}, tag={}, normal_form={:?}, score={:.3}, method={:?})",
            self.word(),
            self.tag(),
            self.normal_form(),
            self.score,
            self.method
        )
    }
}
