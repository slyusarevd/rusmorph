use std::cell::{Cell, OnceCell};
use std::cmp::Reverse;

use super::{Parse, Source, Spelling};
use crate::Error;
use crate::analyzer::distance::levenshtein;
use crate::analyzer::grammar::{Grammeme, GrammemeSet};
use crate::limits::Limits;

// Максимальное расстояние Левенштейна между окончаниями вариантов написания.
const MAX_SPELLING_VARIANT_DISTANCE: usize = 2;

// Любой из этих признаков снижает приоритет формы, если его нет среди желаемых.
const LOW_PRIORITY_GRAMMEMES: GrammemeSet = GrammemeSet::EMPTY
    .with(Grammeme::Infr)
    .with(Grammeme::Slng)
    .with(Grammeme::Arch)
    .with(Grammeme::Erro)
    .with(Grammeme::Dist)
    .with(Grammeme::VEj)
    .with(Grammeme::Incl);

#[derive(Clone, Copy)]
struct FormRequest {
    required: GrammemeSet,
    // При согласовании с числом предпочитаем Coun среди подходящих форм.
    prefer_counting: bool,
}

impl FormRequest {
    fn strict(required: GrammemeSet) -> Self {
        Self {
            required,
            prefer_counting: false,
        }
    }

    // Если нужна счетная форма, она получает приоритет. Затем сравниваем число совпадений,
    // наличие лишних граммем из LOW_PRIORITY_GRAMMEMES и общее число различий.
    fn rank(self, form: GrammemeSet, wanted: GrammemeSet) -> (bool, u32, bool, Reverse<u32>) {
        (
            self.prefer_counting && form.contains(Grammeme::Coun),
            form.intersection(wanted).len(),
            !form.difference(wanted).intersects(LOW_PRIORITY_GRAMMEMES),
            Reverse(form.symmetric_difference(wanted).len()),
        )
    }
}

// Подбирает формы для одного разбора и сохраняет результат проверки вариантов написания.
pub(crate) struct Inflector<'p, 'a> {
    parse: &'p Parse<'a>,
    // Результат проверки и затраты на нее в единицах лимита.
    spelling: Cell<Option<(bool, usize)>>,
}

impl<'p, 'a> Inflector<'p, 'a> {
    pub(crate) fn new(parse: &'p Parse<'a>) -> Self {
        Self {
            parse,
            spelling: Cell::new(None),
        }
    }

    pub(crate) fn parse(&self) -> &'p Parse<'a> {
        self.parse
    }

    pub(crate) fn inflect(&self, required: GrammemeSet) -> Option<Parse<'a>> {
        self.parse
            .inflect_with_spelling(FormRequest::strict(required), Some(self))
    }

    fn spelling_variant(&self, scan: impl FnOnce() -> bool) -> Option<bool> {
        // При повторном обращении списываем столько же единиц лимита, сколько в первый раз.
        if let Some((found, work)) = self.spelling.get() {
            return crate::limits::charge(work).then_some(found);
        }
        let before = crate::limits::remaining_work();
        let found = scan();
        if crate::limits::error().is_some() {
            return None;
        }
        let work = before - crate::limits::remaining_work();
        self.spelling.set(Some((found, work)));
        Some(found)
    }
}

impl<'a> Parse<'a> {
    /// Подбирает одну форму со всеми запрошенными признаками.
    ///
    /// Например, если "стали" разобрано как форма существительного "сталь",
    /// в творительном падеже единственного числа получится "сталью".
    ///
    /// По возможности сохраняет остальные признаки. При пустом списке возвращает исходную форму.
    /// Все формы можно получить через [`lexeme()`](Self::lexeme).
    ///
    /// При запросе местного падежа (`Loc2`) для слова "лес" метод вернет форму "лесу".
    /// У слова "книга" такой формы нет, поэтому результатом будет `Ok(None)`.
    /// Словарные обозначения `Gen1` и `Loc1` равнозначны обычным родительному
    /// (`Gent`) и предложному (`Loct`) падежам соответственно.
    ///
    /// Для несовместимых признаков, например `Sing` и `Plur`, возвращает [`Error::InvalidInput`].
    /// При превышении ограничений анализа метод возвращает [`Error::Limit`].
    pub fn inflect(&self, grammemes: &[Grammeme]) -> Result<Option<Parse<'a>>, Error> {
        let required = with_main_cases(grammemes.iter().copied().collect());
        if required
            .iter()
            .any(|g| required.intersects(GrammemeSet::incompatible_with(g)))
        {
            return Err(Error::InvalidInput(
                "запрошены несовместимые граммемы".into(),
            ));
        }
        Ok(Limits::default().run(|| {
            if required.is_empty() {
                Some(self.clone())
            } else {
                self.inflect_set_raw(required)
            }
        })?)
    }

    /// Возвращает все формы выбранной лексемы с их грамматическими признаками.
    ///
    /// В список входят стилистические варианты и варианты окончаний вроде "мамой" и "мамою".
    /// Написания могут повторяться. Например, "мамы" - родительный падеж единственного
    /// числа и именительный множественного. Порядок форм не зависит от частоты.
    ///
    /// Для предсказанного разбора анализатор строит формы по найденному образцу.
    /// Если превышены ограничения анализа, метод возвращает [`Error::Limit`].
    pub fn lexeme(&self) -> Result<Vec<Parse<'a>>, Error> {
        Ok(Limits::default().run(|| self.lexeme_raw())?)
    }

    /// Возвращает разбор начальной формы выбранного слова.
    ///
    /// Например, для "играли" получится разбор глагола "играть".
    /// Метод сохраняет оценку и способ получения исходного разбора.
    /// Если нужно только написание, используйте [`normal_form()`](Self::normal_form).
    /// При превышении ограничений возвращает [`Error::Limit`].
    ///
    /// ```
    /// let morph = rusmorph::analyzer()?;
    /// let parses = morph.parse("играли")?;
    /// let form = parses[0].normalized()?;
    /// assert_eq!(form.word(), "играть");
    /// assert_eq!(form.tag().pos(), Some(rusmorph::Grammeme::Infn));
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    pub fn normalized(&self) -> Result<Parse<'a>, Error> {
        Ok(Limits::default().run(|| self.normalized_raw())?)
    }

    /// Подбирает форму слова для сочетания с целым неотрицательным числом.
    ///
    /// Работает с существительными, полными прилагательными и полными причастиями.
    /// Метод учитывает падеж исходной формы. С числом 2 из слова "стол"
    /// получится "стола" ("два стола"), а из "столом" - "столами" ("двумя столами").
    ///
    /// Выбор зависит также от рода и одушевленности. Например, если в разборе формы
    /// "красивую" одушевленность не указана, для числа 2 в винительном падеже метод
    /// вернет "красивые" ("две красивые розы"). Для формы "красивых" с признаком
    /// одушевленности в том же падеже результат - "красивых" ("двух красивых лошадей").
    /// С числом 5 "год" дает "лет", "человек" - "человек", а "люди" - "людей".
    /// Для единиц измерения учитывается словарная счетная форма, например "пять вольт".
    /// Если во множественном числе нет формы редкого падежа, используется основной падеж,
    /// как в сочетаниях "в одном лесу" и "в двух лесах".
    ///
    /// Если часть речи не поддерживается или подходящей формы нет, возвращает
    /// `Ok(None)`. При превышении ограничений анализа возвращает [`Error::Limit`].
    ///
    /// ```
    /// let morph = rusmorph::analyzer()?;
    /// let parses = morph.parse("год")?;
    /// assert_eq!(parses[0].make_agree_with_number(5)?.unwrap().word(), "лет");
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    pub fn make_agree_with_number(&self, number: u64) -> Result<Option<Parse<'a>>, Error> {
        Ok(Limits::default().run(|| {
            use Grammeme as G;
            let tag = self.tag();
            let pos = tag.pos()?;
            if !matches!(pos, G::Noun | G::Adjf | G::Prtf) {
                return None;
            }
            let source_case = tag.case().unwrap_or(G::Nomn);
            let last_digit = number % 10;
            let last_two_digits = number % 100;
            let one = last_digit == 1 && last_two_digits != 11;
            let few = (2..=4).contains(&last_digit) && !(12..=14).contains(&last_two_digits);
            let case = source_case.fix_rare_case();
            if case != source_case {
                let grammatical_number = if one && !tag.contains(G::Pltm) {
                    G::Sing
                } else {
                    G::Plur
                };
                let exact =
                    self.inflect_set_raw([grammatical_number, source_case].into_iter().collect());
                // Для множественного числа без особой падежной формы подберем основную.
                if exact.is_some() || grammatical_number == G::Sing {
                    return exact.map(|form| self.prefer_counting_form(form, grammatical_number));
                }
            }
            let direct_case = matches!(case, G::Nomn | G::Accs);
            let (mut grammatical_number, case) = if !direct_case || one {
                (if one { G::Sing } else { G::Plur }, case)
            } else if case == G::Accs && tag.contains(G::Anim) {
                (G::Plur, G::Gent)
            } else if few && pos == G::Noun {
                (G::Sing, G::Gent)
            } else if few && tag.gender() == Some(G::Femn) {
                (G::Plur, case)
            } else {
                (G::Plur, G::Gent)
            };
            if tag.contains(G::Pltm) {
                grammatical_number = G::Plur;
            }
            let mut required = with_main_cases([grammatical_number, case].into_iter().collect());
            if few && case == G::Accs && tag.gender() == Some(G::Femn) {
                required = required.with(G::Inan);
            }
            let request = FormRequest {
                required,
                prefer_counting: pos == G::Noun && grammatical_number == G::Plur && case == G::Gent,
            };
            let form = self.inflect_with_spelling(request, None)?;
            Some(self.prefer_counting_form(form, grammatical_number))
        })?)
    }

    // Для сочетаний с числом предпочитает "лет" и счетные формы слова "человек",
    // сохраняя обычное склонение исходных форм вроде "люди".
    fn prefer_counting_form(&self, form: Parse<'a>, grammatical_number: Grammeme) -> Parse<'a> {
        let counted: &[&str] = match self.normal_form() {
            "год" => &["лет"],
            "человек" => &["человек", "человекам", "человеками", "человеках"],
            _ => return form,
        };
        if grammatical_number != Grammeme::Plur
            || (self.tag().contains(Grammeme::Plur) && !counted.contains(&self.word()))
        {
            return form;
        }
        self.lexeme_raw()
            .into_iter()
            .find(|candidate| {
                counted.contains(&candidate.word())
                    && candidate.tag().contains_all(form.tag().grammemes())
            })
            .unwrap_or(form)
    }

    fn normalized_raw(&self) -> Parse<'a> {
        match &self.source {
            Source::Dict {
                para,
                form_index,
                prefix_len,
            } => self
                .dict_form(*para, *form_index, *prefix_len, 0)
                .unwrap_or_else(|| self.clone()),
            Source::Hyphenated {
                left,
                right,
                left_fixed,
            } => {
                let left = if *left_fixed {
                    (**left).clone()
                } else {
                    left.normalized_raw()
                };
                self.join_hyphenated(left, right.normalized_raw(), *left_fixed)
            }
            Source::Particle { base } => {
                self.with_particle(base.normalized_raw(), self.particle_after(base))
            }
            Source::Prefixed { base } => {
                self.with_prefix_form(base.normalized_raw(), self.prefix_before(base))
            }
            Source::Initials { tags } => tags
                .first()
                .filter(|_| crate::limits::charge(1) && crate::limits::result())
                .map(|&tag| self.initial_form(tag))
                .unwrap_or_else(|| self.clone()),
            Source::Fixed => self.clone(),
        }
    }

    pub(crate) fn inflect_set_raw(&self, required_grammemes: GrammemeSet) -> Option<Parse<'a>> {
        self.inflect_with_spelling(FormRequest::strict(required_grammemes), None)
    }

    fn inflect_with_spelling(
        &self,
        request: FormRequest,
        inflector: Option<&Inflector<'_, 'a>>,
    ) -> Option<Parse<'a>> {
        match &self.source {
            Source::Dict {
                para,
                form_index,
                prefix_len,
            } => self.inflect_dict(*para, *form_index, *prefix_len, request, inflector),
            Source::Hyphenated { .. } | Source::Initials { .. } => self.inflect_lexeme(request),
            Source::Particle { base } => Some(self.with_particle(
                base.inflect_with_spelling(request, None)?,
                self.particle_after(base),
            )),
            Source::Prefixed { base } => Some(self.with_prefix_form(
                base.inflect_with_spelling(request, None)?,
                self.prefix_before(base),
            )),
            Source::Fixed => self
                .tag()
                .contains_all(request.required)
                .then(|| self.clone()),
        }
    }

    pub(crate) fn lexeme_raw(&self) -> Vec<Parse<'a>> {
        match &self.source {
            Source::Dict {
                para,
                form_index,
                prefix_len,
            } => {
                let form_count = self.morph.dictionary().paradigm(*para).len();
                let mut forms = Vec::with_capacity(form_count);
                forms.extend(
                    (0..form_count)
                        .take_while(|_| crate::limits::charge(1))
                        .filter_map(|target| {
                            self.dict_form(*para, *form_index, *prefix_len, target as u16)
                        }),
                );
                forms
            }
            Source::Hyphenated {
                left,
                right,
                left_fixed,
            } => self.hyphenated_lexeme(left, right, *left_fixed),
            Source::Particle { base } => base
                .lexeme_raw()
                .into_iter()
                .map(|base_form| self.with_particle(base_form, self.particle_after(base)))
                .collect(),
            Source::Prefixed { base } => base
                .lexeme_raw()
                .into_iter()
                .map(|base_form| self.with_prefix_form(base_form, self.prefix_before(base)))
                .collect(),
            Source::Initials { tags } => {
                let count = (0..tags.len())
                    .take_while(|_| crate::limits::charge(2) && crate::limits::result())
                    .count();
                tags[..count]
                    .iter()
                    .map(|&tag_id| self.initial_form(tag_id))
                    .collect()
            }
            Source::Fixed => vec![self.clone()],
        }
    }

    fn initial_form(&self, tag_id: u16) -> Parse<'a> {
        Parse {
            tag_id,
            prob: 0,
            ..self.clone()
        }
    }

    fn hyphenated_lexeme(&self, left: &Self, right: &Self, left_fixed: bool) -> Vec<Self> {
        if !left_fixed && right.is_invariable() {
            return left
                .lexeme_raw()
                .into_iter()
                .take_while(|_| crate::limits::charge(1))
                .map(|form| self.join_hyphenated(form, right.clone(), left_fixed))
                .collect();
        }

        let left_forms = if left_fixed {
            vec![left.clone()]
        } else {
            left.lexeme_raw()
        };
        let left_forms: Vec<_> = left_forms
            .into_iter()
            .map(|form| {
                let grammemes = compound_grammemes(form.tag().grammemes());
                (form, grammemes)
            })
            .collect();
        // Для каждой формы правой части выбираем левую с наименьшим числом
        // различий в граммемах. При равенстве берем первую по порядку.
        right
            .lexeme_raw()
            .into_iter()
            .take_while(|_| crate::limits::charge(1))
            .filter_map(|right_form| {
                let right_grammemes = compound_grammemes(right_form.tag().grammemes());
                let (left_form, _) = left_forms
                    .iter()
                    .take_while(|_| crate::limits::charge(1))
                    .min_by_key(|(_, grammemes)| {
                        grammemes.symmetric_difference(right_grammemes).len()
                    })?;
                Some(self.join_hyphenated(left_form.clone(), right_form, left_fixed))
            })
            .collect()
    }

    fn inflect_lexeme(&self, request: FormRequest) -> Option<Parse<'a>> {
        let mut forms = self.lexeme_raw();
        let wanted = with_main_cases(self.tag().updated_grammemes(request.required));
        let required_grammemes = with_main_cases(request.required);
        let mut best = None;
        for (index, form) in forms.iter().enumerate() {
            if !crate::limits::charge(1) {
                return None;
            }
            let grammemes = with_main_cases(form.tag().grammemes());
            if grammemes.contains_all(required_grammemes) {
                let rank = request.rank(grammemes, wanted);
                if best.is_none_or(|(_, best_rank)| rank > best_rank) {
                    best = Some((index, rank));
                }
            }
        }
        let (index, _) = best?;
        Some(forms.swap_remove(index))
    }

    fn dict_form(
        &self,
        para: u16,
        form_index: u16,
        prefix_len: usize,
        target: u16,
    ) -> Option<Parse<'a>> {
        let dict = self.morph.dictionary();
        if !crate::limits::result() || !crate::limits::charge(self.word.len() + 1) {
            return None;
        }
        let (head, body) = self.word.split_at(prefix_len);
        let stem = dict.stem(body, para, form_index)?;
        let form = dict.paradigm(para).form(usize::from(target));
        let word = if target == form_index {
            self.word.clone()
        } else {
            let mut word = String::with_capacity(
                head.len() + form.prefix.len() + stem.len() + form.suffix.len(),
            );
            word.push_str(head);
            word.push_str(form.prefix);
            word.push_str(stem);
            word.push_str(form.suffix);
            word.into()
        };
        Some(self.derive(
            word,
            form.tag_id,
            Source::Dict {
                para,
                form_index: target,
                prefix_len,
            },
        ))
    }

    fn inflect_dict(
        &self,
        para: u16,
        form_index: u16,
        prefix_len: usize,
        request: FormRequest,
        inflector: Option<&Inflector<'_, 'a>>,
    ) -> Option<Parse<'a>> {
        let dict = self.morph.dictionary();
        let paradigm = dict.paradigm(para);
        let tag = self.tag();
        let current_tag_id = paradigm.tag_id(form_index as usize);
        let current_suffix = paradigm.suffix(form_index as usize);
        let preserve_spelling = !(tag.contains(Grammeme::Abbr) && tag.contains(Grammeme::Anum));
        let scan = || {
            preserve_spelling
                && (0..paradigm.len()).any(|other_index| {
                    crate::limits::charge(1)
                        && other_index != form_index as usize
                        && paradigm.tag_id(other_index) == current_tag_id
                        && levenshtein(paradigm.suffix(other_index), current_suffix)
                            <= MAX_SPELLING_VARIANT_DISTANCE
                })
        };
        let has_spelling_variant = match inflector {
            Some(inflector) => inflector.spelling_variant(scan)?,
            None => scan(),
        };
        if !crate::limits::charge(paradigm.len()) {
            return None;
        }
        let wanted = with_main_cases(tag.updated_grammemes(request.required));
        let required_grammemes = with_main_cases(request.required);
        let mut best = None;
        for candidate_index in 0..paradigm.len() {
            let form_tag = self.morph.tag_by_id(paradigm.tag_id(candidate_index));
            let grammemes = with_main_cases(form_tag.grammemes());
            if !grammemes.contains_all(required_grammemes) {
                continue;
            }
            // При равной оценке по граммемам предпочитаем вариант написания,
            // у которого больше первых букв окончания совпадает с исходным окончанием.
            let shared_suffix_start = if has_spelling_variant {
                common_prefix_len(current_suffix, paradigm.suffix(candidate_index))
            } else {
                0
            };
            let rank = (request.rank(grammemes, wanted), shared_suffix_start);
            if best.is_none_or(|(best_rank, _)| rank > best_rank) {
                best = Some((rank, candidate_index as u16));
            }
        }
        let (_, target) = best?;
        self.dict_form(para, form_index, prefix_len, target)
    }

    fn join_hyphenated(&self, left: Parse<'a>, right: Parse<'a>, left_fixed: bool) -> Parse<'a> {
        crate::limits::charge(left.word.len() + right.word.len() + 1);
        crate::limits::result();
        self.derive(
            format!("{}-{}", left.word(), right.word()).into(),
            Self::hyphenated_tag(&left, &right, left_fixed),
            Source::Hyphenated {
                left: Box::new(left),
                right: Box::new(right),
                left_fixed,
            },
        )
    }

    // Возвращает частицу вместе с дефисом.
    fn particle_after(&self, base: &Self) -> &str {
        &self.word[base.word.len()..]
    }

    // Возвращает приставку, отделенную при разборе.
    fn prefix_before(&self, base: &Self) -> &str {
        &self.word[..self.word.len() - base.word.len()]
    }

    fn with_particle(&self, base: Parse<'a>, particle: &str) -> Parse<'a> {
        self.derive(
            format!("{}{}", base.word(), particle).into(),
            base.tag_id,
            Source::Particle {
                base: Box::new(base),
            },
        )
    }

    fn with_prefix_form(&self, base: Parse<'a>, prefix: &str) -> Parse<'a> {
        crate::limits::charge(prefix.len() + base.word.len() + 1);
        crate::limits::result();
        self.derive(
            format!("{prefix}{}", base.word()).into(),
            base.tag_id,
            Source::Prefixed {
                base: Box::new(base),
            },
        )
    }

    fn derive(&self, word: Spelling, tag_id: u16, source: Source<'a>) -> Parse<'a> {
        Parse {
            morph: self.morph,
            word,
            tag_id,
            normal_form: OnceCell::from(self.normal_form_arc().clone()),
            score: self.score,
            method: self.method,
            source,
            prob: 0,
        }
    }
}

// Для поиска форм заменяет Gen1 на Gent, а Loc1 - на Loct.
fn with_main_cases(mut set: GrammemeSet) -> GrammemeSet {
    for (numbered, main) in [
        (Grammeme::Gen1, Grammeme::Gent),
        (Grammeme::Loc1, Grammeme::Loct),
    ] {
        if set.contains(numbered) {
            set = set.without(numbered).with(main);
        }
    }
    set
}

// При согласовании частей составного слова считает окончания "-ою" и "-ею" равнозначными.
fn compound_grammemes(set: GrammemeSet) -> GrammemeSet {
    let set = with_main_cases(set);
    if set.contains(Grammeme::VOy) {
        set.without(Grammeme::VOy).with(Grammeme::VEy)
    } else {
        set
    }
}

fn common_prefix_len(left: &str, right: &str) -> usize {
    left.chars()
        .zip(right.chars())
        .take_while(|(left_char, right_char)| left_char == right_char)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Grammeme::{Datv, Gent, Plur, Sing};
    use crate::limits::{self, LimitError};

    #[test]
    fn number_agreement_preserves_rare_singulars_and_finds_their_plural() {
        use Grammeme::{Gen2, Loc2, Loct};
        let morph = crate::analyzer().unwrap();
        for (word, rare, plural_case, plural_word) in [
            ("лесу", Loc2, Loct, "лесах"),
            ("берегу", Loc2, Loct, "берегах"),
            ("чаю", Gen2, Gent, "чаёв"),
        ] {
            let parses = morph.parse(word).unwrap();
            let parse = parses.iter().find(|p| p.tag().contains(rare)).unwrap();
            let singular = parse.make_agree_with_number(21).unwrap().unwrap();
            assert_eq!(singular.word(), word);
            assert!(singular.tag().contains(rare));
            assert!(parse.inflect(&[rare, Plur]).unwrap().is_none());
            let plural = parse.make_agree_with_number(2).unwrap().unwrap();
            assert_eq!(plural.word(), plural_word);
            assert!(plural.tag().contains(Plur) && plural.tag().contains(plural_case));
        }
    }

    #[test]
    fn number_agreement_selects_counting_forms_of_units() {
        use Grammeme::{Ablt, Accs, Coun, Nomn};
        let morph = crate::analyzer().unwrap();
        for (word, case, quantity, expected, counted) in [
            ("вольт", Nomn, 5, "вольт", true),
            ("ом", Nomn, 0, "ом", true),
            ("вольт", Accs, 12, "вольт", true),
            ("вольт", Nomn, 21, "вольт", false),
            ("вольт", Nomn, 22, "вольта", false),
            ("вольтом", Ablt, 5, "вольтами", false),
            ("вольта", Gent, 2, "вольт", true),
            ("вольта", Gent, 5, "вольт", true),
        ] {
            let parses = morph.parse(word).unwrap();
            let parse = parses
                .iter()
                .find(|p| p.tag().contains(Sing) && p.tag().contains(case))
                .unwrap();
            let form = parse.make_agree_with_number(quantity).unwrap().unwrap();
            assert_eq!(form.word(), expected, "{quantity} × {word}");
            assert_eq!(form.tag().contains(Coun), counted, "{quantity} × {word}");
        }
    }

    #[test]
    fn a_reused_spelling_check_spends_the_original_work() {
        let morph = crate::analyzer().unwrap();
        for word in ["столом", "большою", "9-ого"] {
            let parses = morph.parse(word).unwrap();
            let parse = parses.iter().find(|parse| parse.is_known()).unwrap();
            let run = |reuse: bool, max_work, max_results| {
                Limits {
                    max_work,
                    max_results,
                }
                .run(|| {
                    let batch = Inflector::new(parse);
                    let forms = [[Sing, Gent], [Plur, Datv]].map(|required| {
                        let required = required.into_iter().collect();
                        let form = if reuse {
                            batch.inflect(required)
                        } else {
                            parse.inflect_set_raw(required)
                        };
                        form.map(|form| (form.word().to_owned(), form.tag_id))
                    });
                    (forms, max_work - limits::remaining_work())
                })
            };
            let (expected, work) = run(false, usize::MAX, 2).unwrap();
            assert!(expected.iter().all(Option::is_some), "{word}");
            assert_eq!(run(true, work, 2), Ok((expected, work)), "{word}");
            assert_eq!(
                run(true, work - 1, 2),
                Err(LimitError::WorkLimitExceeded),
                "{word}"
            );
            assert_eq!(
                run(true, work, 1),
                Err(LimitError::ResultLimitExceeded),
                "{word}"
            );
        }
    }

    #[test]
    fn initial_lexeme_reserves_only_the_permitted_forms() {
        use crate::LimitError::{ResultLimitExceeded, WorkLimitExceeded};
        use crate::Method;

        let morph = crate::analyzer().unwrap();
        let parses = morph.parse("Ё").unwrap();
        for (kind, total) in [(Grammeme::Name, 6), (Grammeme::Patr, 12)] {
            let parse = parses
                .iter()
                .find(|p| p.method() == Method::Initials && p.tag().contains(kind))
                .unwrap();
            for (max_work, max_results, count, expected) in [
                (1, 0, 0, Err(WorkLimitExceeded)),
                (2, 0, 0, Err(ResultLimitExceeded)),
                (3, 1, 1, Err(WorkLimitExceeded)),
                (4, 1, 1, Err(ResultLimitExceeded)),
                (2 * total, total, total, Ok(())),
            ] {
                let outcome = Limits {
                    max_work,
                    max_results,
                }
                .run(|| {
                    let forms = parse.lexeme_raw();
                    assert_eq!(forms.len(), count);
                    assert_eq!(forms.capacity(), count);
                });
                assert_eq!(outcome, expected);
            }
        }
    }
}
