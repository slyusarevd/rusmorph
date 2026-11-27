use super::{Cases, WordForms, WordVariant};
use crate::Case;
use crate::analyzer::Analyzer;
use crate::analyzer::parse::Inflector;
use crate::{Grammeme as G, GrammemeSet, Parse, limits};

pub(super) fn inflect(morph: &Analyzer, word: &str) -> WordForms {
    let mut forms = WordForms {
        singular: Vec::new(),
        plural: Vec::new(),
    };
    for parse in morph.parse_raw(word) {
        let inflector = Inflector::new(&parse);
        inflect_number(&inflector, G::Sing, &mut forms.singular);
        inflect_number(&inflector, G::Plur, &mut forms.plural);
        if limits::error().is_some() {
            break;
        }
    }
    forms
}

fn inflect_number(inflector: &Inflector<'_, '_>, number: G, variants: &mut Vec<WordVariant>) {
    let parse = inflector.parse();
    if !limits::charge(1) {
        return;
    }
    let tag = parse.tag();
    let Some(pos @ (G::Noun | G::Adjf | G::Prtf | G::Npro | G::Numr)) = tag.pos() else {
        push_variant(
            variants,
            parse,
            Cases::from_array(std::array::from_fn(|_| None)),
        );
        return;
    };
    // У числительных вроде "пять" нет грамматического числа, поэтому обе таблицы совпадают.
    let has_number = pos != G::Numr || tag.grammatical_number().is_some();
    let mut required = GrammemeSet::single(pos);
    if has_number {
        required = required.with(number);
    }
    let gender = tag.gender();
    let use_gender = number == G::Sing || !has_number;
    let genders: &[Option<G>] = match (use_gender, gender) {
        (true, None) => &[Some(G::Masc), Some(G::Femn), Some(G::Neut), Some(G::MsF)],
        (true, Some(G::MsF)) => &[Some(G::Masc), Some(G::Femn), Some(G::MsF)],
        (true, Some(gender)) => &[Some(gender)],
        (false, _) => &[None],
    };
    let mut has_forms = false;
    for &gender in genders {
        if gender.is_some_and(|gender| inflector.inflect(required.with(gender)).is_none()) {
            continue;
        }
        for_each_table(inflector, required, gender, |forms| {
            if forms.values().into_iter().any(Option::is_some) {
                has_forms = true;
                push_variant(variants, parse, forms);
            }
        });
    }

    // Если формы не нашлись, повторяем подбор с исходными признаками.
    // Здесь сохраняем и полностью пустую таблицу.
    if !has_forms && limits::charge(1) {
        let gender = if use_gender { gender } else { None };
        for_each_table(inflector, required, gender, |forms| {
            push_variant(variants, parse, forms)
        });
    }
}

fn for_each_table(
    inflector: &Inflector<'_, '_>,
    required: GrammemeSet,
    gender: Option<G>,
    mut visit: impl FnMut(Cases<Option<String>>),
) {
    let accusative = required.with(G::Accs);
    let source_animacy = inflector.parse().tag().animacy();
    let animacies: &[G] = match source_animacy {
        Some(value) => &[value],
        None => &[G::Anim, G::Inan],
    };
    let mut forms: Option<Cases<Option<String>>> = None;
    for &animacy in animacies {
        if !limits::charge(1) {
            return;
        }
        let inflected = match with_gender(inflector, accusative.with(animacy), gender) {
            Some(form) => Some(form),
            None => match with_gender(inflector, accusative, gender) {
                // Если в теге не указана одушевленность, форма подходит для обоих вариантов таблицы.
                Some(form) if form.tag().animacy().is_none() => Some(form),
                Some(_) if source_animacy.is_none() => continue,
                _ => None,
            },
        };
        let word = inflected.as_ref().map(Parse::word);
        if let Some(table) = &mut forms {
            if table.accusative.as_deref() != word {
                visit(table.clone());
                table.accusative = word.map(str::to_owned);
            }
        } else {
            // Остальные пять падежей одинаковы для обеих форм винительного.
            forms = Some(Cases::from_array(Case::ALL.map(|case| {
                if case == Case::Accs {
                    word.map(str::to_owned)
                } else {
                    with_gender(inflector, required.with(case.grammeme()), gender)
                        .map(|form| form.word().to_owned())
                }
            })));
        }
    }
    if let Some(table) = forms {
        visit(table);
    }
}

fn with_gender<'a>(
    inflector: &Inflector<'_, 'a>,
    required: GrammemeSet,
    gender: Option<G>,
) -> Option<Parse<'a>> {
    match gender {
        Some(gender) => inflector.inflect(required.with(gender)).or_else(|| {
            inflector
                .inflect(required)
                .filter(|form| form.tag().gender().is_none())
        }),
        None => inflector.inflect(required),
    }
}

fn push_variant(variants: &mut Vec<WordVariant>, parse: &Parse<'_>, forms: Cases<Option<String>>) {
    let normal_form = parse.normal_form();
    let bytes = forms
        .values()
        .into_iter()
        .map(|form| form.as_ref().map_or(0, String::len))
        .sum::<usize>()
        + normal_form.len();
    for existing in variants.iter_mut() {
        if !limits::charge(bytes + 1) {
            return;
        }
        if existing.normal_form == normal_form && existing.forms == forms {
            existing.is_known |= parse.is_known();
            return;
        }
    }
    if limits::result() && limits::charge(bytes + 1) {
        variants.push(WordVariant {
            normal_form: normal_form.into(),
            forms,
            is_known: parse.is_known(),
        });
    }
}
