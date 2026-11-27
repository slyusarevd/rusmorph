use super::Analyzer;
use crate::analyzer::grammar::Grammeme;
use crate::analyzer::parse::{Method, Parse, Source, cell};
use crate::analyzer::tag::Tag;

const FIXED_LEFT_PARTS: [&str; 10] = [
    "альфа",
    "бета",
    "бизнес",
    "веб",
    "гамма",
    "дельта",
    "джаз",
    "интернет",
    "рок",
    "фитнес",
];
const PARTICLES_AFTER_HYPHEN: [&str; 8] =
    ["-то", "-ка", "-таки", "-де", "-тко", "-тка", "-с", "-ста"];

const HYPHEN_PARTICLE_SCORE: f64 = 0.9;
const HYPHEN_ADVERB_SCORE: f64 = 0.7;
const HYPHEN_LEFT_FIXED_SCORE: f64 = 0.75;

impl Analyzer {
    fn hyphenated<'a>(
        &'a self,
        left: Parse<'a>,
        right: Parse<'a>,
        score: f64,
        is_left_fixed: bool,
    ) -> Parse<'a> {
        Parse {
            morph: self,
            word: format!("{}-{}", left.word(), right.word()).into(),
            tag_id: Parse::hyphenated_tag(&left, &right, is_left_fixed),
            normal_form: cell(format!("{}-{}", left.normal_form(), right.normal_form())),
            score,
            method: Method::Hyphenated,
            source: Source::Hyphenated {
                left: Box::new(left),
                right: Box::new(right),
                left_fixed: is_left_fixed,
            },
            prob: 0,
        }
    }

    pub(super) fn unit_hyphen_particle<'a>(
        &'a self,
        lower: &str,
        depth: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        let start = out.len();
        for particle in PARTICLES_AFTER_HYPHEN {
            let Some(base) = lower.strip_suffix(particle) else {
                continue;
            };
            if base.is_empty() {
                continue;
            }
            for base_parse in self.sub_parse(base, depth + 1) {
                let word = format!("{}{particle}", base_parse.word()).into();
                let normal_form = cell(format!("{}{particle}", base_parse.normal_form()));
                let score = base_parse.score * HYPHEN_PARTICLE_SCORE;
                Self::push_unique(
                    out,
                    start,
                    Parse {
                        morph: self,
                        word,
                        tag_id: base_parse.tag_id,
                        normal_form,
                        score,
                        method: Method::HyphenParticle,
                        source: Source::Particle {
                            base: Box::new(base_parse),
                        },
                        prob: 0,
                    },
                );
            }
            return;
        }
    }

    pub(super) fn unit_hyphen_adverb<'a>(
        &'a self,
        lower: &str,
        depth: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        let Some(rest) = lower.strip_prefix("по-") else {
            return;
        };
        // После "по-" должно остаться хотя бы два символа.
        if rest.chars().nth(1).is_none() {
            return;
        }
        let has_adjective_datv_reading = self.sub_parse(rest, depth + 1).iter().any(|parse| {
            let tag = parse.tag();
            tag.contains(Grammeme::Adjf)
                && tag.contains(Grammeme::Sing)
                && tag.contains(Grammeme::Datv)
        });
        if has_adjective_datv_reading {
            self.push_fixed(
                out,
                lower,
                self.special.advb,
                HYPHEN_ADVERB_SCORE,
                Method::HyphenAdverb,
            );
        }
    }

    pub(super) fn unit_hyphenated<'a>(
        &'a self,
        lower: &str,
        depth: usize,
        out: &mut Vec<Parse<'a>>,
    ) {
        let Some((left, right)) = lower.split_once('-') else {
            return;
        };
        if left.is_empty() || right.is_empty() || right.contains('-') {
            return;
        }
        if self
            .known_prefixes
            .with_same_first_char(left)
            .iter()
            .any(|&(_, prefix)| prefix.strip_suffix('-') == Some(left))
        {
            return;
        }
        let mut right_parses = self.sub_parse(right, depth + 1);
        let mut left_parses = self.sub_parse(left, depth + 1);
        if !crate::limits::charge(
            FIXED_LEFT_PARTS.len() + 3 * left_parses.len() + 3 * right_parses.len(),
        ) {
            return;
        }
        let right_has_surname = right_parses
            .iter()
            .any(|p| p.tag().contains(Grammeme::Surn));
        let surname_pair_available =
            right_has_surname && left_parses.iter().any(|p| p.tag().contains(Grammeme::Surn));
        // Если правая часть не распознана как фамилия, а для левой в словаре есть
        // склоняемое существительное без признака Surn, отбрасываем варианты,
        // в которых левая часть - несклоняемая фамилия.
        if !right_has_surname
            && left_parses.iter().any(|p| {
                p.is_known()
                    && p.tag().contains(Grammeme::Noun)
                    && !p.tag().contains(Grammeme::Surn)
                    && !p.is_invariable()
            })
        {
            left_parses.retain(|p| !p.tag().contains(Grammeme::Surn) || !p.is_invariable());
        }
        let fixed_left = (FIXED_LEFT_PARTS.contains(&left)
            || left_parses
                .iter()
                .any(|p| p.tag().contains(Grammeme::Noun) && p.is_invariable()))
            && right_parses
                .iter()
                .any(|p| p.tag().contains(Grammeme::Noun));
        right_parses.retain(|p| {
            !p.tag().contains(Grammeme::Unkn) && (!fixed_left || p.tag().contains(Grammeme::Noun))
        });
        if right_parses.is_empty() {
            return;
        }
        let start = out.len();
        let mut paired_surnames = vec![false; right_parses.len()];
        for left_parse in &left_parses {
            let left_tag = left_parse.tag();
            let left_surname = left_tag.contains(Grammeme::Surn);
            if fixed_left && !(surname_pair_available && left_surname) {
                continue;
            }
            if left.ends_with('о') && left_tag.contains(Grammeme::Poss) && !left_parse.is_known() {
                continue;
            }
            let left_features = agreement_features(left_tag);
            for (index, right_parse) in right_parses.iter().enumerate() {
                if !crate::limits::charge(1) {
                    return;
                }
                let right_surname = right_parse.tag().contains(Grammeme::Surn);
                if (surname_pair_available && left_surname != right_surname)
                    || agreement_features(right_parse.tag()) != left_features
                    || !genders_agree(left_tag, right_parse.tag())
                {
                    continue;
                }
                let score = left_parse.score * right_parse.score;
                let surname_pair = left_surname && right_surname;
                paired_surnames[index] |= surname_pair;
                let joined = self.hyphenated(
                    left_parse.clone(),
                    right_parse.clone(),
                    score,
                    surname_pair && left_parse.is_invariable(),
                );
                Self::push_unique(out, start, joined);
            }
        }

        // В запасном разборе склоняется только правая часть. Если есть согласованные пары,
        // берем их наименьшую оценку как дополнительный множитель.
        let fixed_fallback_scale = out[start..]
            .iter()
            .map(|parse| parse.score)
            .reduce(f64::min)
            .unwrap_or(1.0);
        for (right_parse, paired_surname) in right_parses.into_iter().zip(paired_surnames) {
            if paired_surname {
                continue;
            }
            let left_parse = self.fixed(left, self.special.unkn, 1.0, Method::Unknown);
            let score = right_parse.score * HYPHEN_LEFT_FIXED_SCORE * fixed_fallback_scale;
            let joined = self.hyphenated(left_parse, right_parse, score, true);
            Self::push_unique(out, start, joined);
        }
    }
}

fn agreement_features(tag: &Tag) -> [Option<Grammeme>; 5] {
    [
        tag.pos(),
        tag.grammatical_number(),
        tag.case().map(Grammeme::fix_rare_case),
        tag.person(),
        tag.tense(),
    ]
}

fn genders_agree(left: &Tag, right: &Tag) -> bool {
    use Grammeme as G;
    if !left.contains(G::Sing) {
        return true;
    }
    let surname_pair = left.contains(G::Surn) && right.contains(G::Surn);
    let adjective = matches!(left.pos(), Some(G::Adjf | G::Adjs));
    if !surname_pair && !adjective {
        return true;
    }
    match (left.gender(), right.gender()) {
        (Some(G::MsF), Some(G::Masc | G::Femn)) | (Some(G::Masc | G::Femn), Some(G::MsF)) => true,
        (a, b) => a == b,
    }
}

#[cfg(test)]
mod tests {
    use crate::Grammeme as G;
    use crate::analyzer::test_support::{dictionary, selected};

    #[test]
    fn productive_compound_preserves_animacy_and_restores_the_head() {
        let morph = dictionary();
        let lemma = "джаз-гитарист";
        let parse = selected(morph, lemma, lemma, &[G::Noun, G::Nomn, G::Sing, G::Anim]);
        let plural = parse.inflect(&[G::Plur, G::Accs]).unwrap().unwrap();
        assert_eq!(plural.word(), "джаз-гитаристов");
        assert_eq!(plural.normal_form(), lemma);
        let restored = plural.inflect(&[G::Nomn, G::Sing]).unwrap().unwrap();
        assert_eq!(restored.word(), lemma);
    }
}
