use std::borrow::Cow;
use std::collections::HashMap;

use super::{Analyzer, KnownPrefixes, SpecialTags};
use crate::Case;
use crate::analyzer::tag::Tag;
use crate::analyzer::{Error, grammar::Grammeme};
use crate::dict::{Dictionary, NamesDb};

/// Создает анализатор со встроенным морфологическим словарем и базой имен.
pub fn analyzer() -> Result<Analyzer, Error> {
    let dict = Dictionary::from_static(crate::data::DICT)?;
    let names = NamesDb::from_static(crate::data::NAMES)?;
    let (tags, special) = load_tags(&dict);
    Ok(Analyzer {
        dict,
        tags,
        special,
        known_prefixes: KnownPrefixes::from_rules(),
        names,
    })
}

fn load_tags(dict: &Dictionary) -> (Vec<Tag>, SpecialTags) {
    let mut tags = Vec::with_capacity(dict.tag_count());
    let mut id_by_text = HashMap::with_capacity(dict.tag_count());
    for id in 0..dict.tag_count() as u16 {
        let text = dict.tag_str(id);
        tags.push(Tag::parse(text));
        id_by_text.insert(Cow::Borrowed(text), id);
    }
    let special = SpecialTags::new(|text| {
        if let Some(&id) = id_by_text.get(text) {
            return id;
        }
        let id = tags.len() as u16;
        tags.push(Tag::parse(text));
        id_by_text.insert(Cow::Owned(text.to_owned()), id);
        id
    });
    (tags, special)
}

impl SpecialTags {
    fn new(mut intern: impl FnMut(&str) -> u16) -> Self {
        // У инициалов имен своя парадигма для каждого рода. У инициалов отчеств она общая
        // и начинается с формы мужского рода в именительном падеже.
        let initials = [
            (Grammeme::Name, &[Grammeme::Masc][..]),
            (Grammeme::Name, &[Grammeme::Femn][..]),
            (Grammeme::Patr, &[Grammeme::Masc, Grammeme::Femn][..]),
        ]
        .map(|(kind, genders)| {
            let mut tag_ids = Vec::with_capacity(genders.len() * Case::ALL.len());
            for gender in genders {
                for case in Case::ALL {
                    tag_ids.push(intern(&format!(
                        "NOUN,anim,{gender},Sgtm,{kind},Fixd,Abbr,Init sing,{case}"
                    )));
                }
            }
            tag_ids
        });
        Self {
            latn: intern("LATN"),
            pnct: intern("PNCT"),
            numb_intg: intern("NUMB,intg"),
            numb_real: intern("NUMB,real"),
            romn: intern("ROMN"),
            unkn: intern("UNKN"),
            advb: intern("ADVB"),
            initials,
        }
    }
}
