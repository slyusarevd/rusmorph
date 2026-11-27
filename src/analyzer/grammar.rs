//! Граммемы OpenCorpora, категории, наборы признаков и падежи.

use std::fmt;
use std::str::FromStr;

/// Группа грамматических признаков, например число, род или падеж.
///
/// Категория [`Number`](Self::Number) объединяет единственное и множественное число.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Category {
    /// Часть речи
    Pos,
    /// Одушевленность
    Animacy,
    /// Род
    Gender,
    /// Число
    Number,
    /// Падеж
    Case,
    /// Вид
    Aspect,
    /// Переходность
    Transitivity,
    /// Лицо
    Person,
    /// Время
    Tense,
    /// Наклонение
    Mood,
    /// Участие говорящего в действии, к которому он призывает.
    Involvement,
    /// Залог
    Voice,
}

impl Category {
    fn grammemes(self) -> GrammemeSet {
        const COUNT: usize = Category::Voice as usize + 1;
        static MASKS: [GrammemeSet; COUNT] = {
            let mut masks = [GrammemeSet::EMPTY; COUNT];
            let mut index = 0;
            while index < Grammeme::ALL.len() {
                let grammeme = Grammeme::ALL[index];
                if let Some(category) = grammeme.category() {
                    let slot = category as usize;
                    masks[slot] = masks[slot].with(grammeme);
                }
                index += 1;
            }
            masks
        };
        MASKS[self as usize]
    }
}

macro_rules! grammemes {
    ($( $variant:ident = $name:literal $(, $cat:ident)? => $description:literal; )*) => {
        /// Отдельный грамматический признак слова, например множественное число или творительный падеж.
        ///
        /// Например, "столами" - существительное
        /// ([`Noun`](Self::Noun)) во множественном числе ([`Plur`](Self::Plur))
        /// и творительном падеже ([`Ablt`](Self::Ablt)).
        ///
        /// В [`Tag`](crate::Tag) признаки записываются кодами, например `NOUN` для [`Noun`](Self::Noun).
        /// У анализатора есть и собственные признаки, например [`Numb`](Self::Numb) для записи числа цифрами.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[non_exhaustive]
        #[repr(u8)]
        pub enum Grammeme {
            $( #[doc = concat!($description, " (`", $name, "`)")] $variant, )*
        }

        impl Grammeme {
            /// Все признаки в порядке их объявления.
            pub const ALL: &'static [Grammeme] = &[ $( Grammeme::$variant, )* ];

            /// Код признака, например `"NOUN"` для [`Noun`](Self::Noun).
            pub const fn name(self) -> &'static str {
                match self { $( Grammeme::$variant => $name, )* }
            }

            /// Возвращает категорию признака, например [`Category::Number`] для [`Sing`](Self::Sing).
            /// Возвращает `None` для признаков без категории, например [`Surn`](Self::Surn) ("фамилия").
            pub const fn category(self) -> Option<Category> {
                match self { $( Grammeme::$variant => grammemes!(@cat $($cat)?), )* }
            }

            /// Ищет признак по коду с учетом регистра. Например, `"NOUN"`
            /// соответствует `Some(Grammeme::Noun)`, а `"noun"` - `None`.
            pub fn from_name(name: &str) -> Option<Grammeme> {
                match name { $( $name => Some(Grammeme::$variant), )* _ => None }
            }
        }
    };
    (@cat) => { None };
    (@cat $cat:ident) => { Some(Category::$cat) };
}

grammemes! {
    Noun = "NOUN", Pos => "Имя существительное";
    Adjf = "ADJF", Pos => "Имя прилагательное (полное)";
    Adjs = "ADJS", Pos => "Имя прилагательное (краткое)";
    Comp = "COMP", Pos => "Сравнительная степень";
    Verb = "VERB", Pos => "Глагол (спрягаемая форма)";
    Infn = "INFN", Pos => "Глагол (инфинитив)";
    Prtf = "PRTF", Pos => "Причастие (полное)";
    Prts = "PRTS", Pos => "Причастие (краткое)";
    Grnd = "GRND", Pos => "Деепричастие";
    Numr = "NUMR", Pos => "Числительное";
    Advb = "ADVB", Pos => "Наречие";
    Npro = "NPRO", Pos => r#"Местоимение-существительное, например «она»"#;
    Pred = "PRED", Pos => r#"Слово категории состояния (предикатив), например «можно»"#;
    Prep = "PREP", Pos => "Предлог";
    Conj = "CONJ", Pos => "Союз";
    Prcl = "PRCL", Pos => "Частица";
    Intj = "INTJ", Pos => "Междометие";
    Anim = "anim", Animacy => "Одушевленное";
    Inan = "inan", Animacy => "Неодушевленное";
    Masc = "masc", Gender => "Мужской род";
    Femn = "femn", Gender => "Женский род";
    Neut = "neut", Gender => "Средний род";
    MsF = "ms-f", Gender => "Общий род (мужской или женский)";
    Sing = "sing", Number => "Единственное число";
    Plur = "plur", Number => "Множественное число";
    Sgtm = "Sgtm" => "Только единственное число";
    Pltm = "Pltm" => "Только множественное число";
    Fixd = "Fixd" => "Неизменяемое";
    Nomn = "nomn", Case => "Именительный падеж";
    Gent = "gent", Case => "Родительный падеж";
    Datv = "datv", Case => "Дательный падеж";
    Accs = "accs", Case => "Винительный падеж";
    Ablt = "ablt", Case => "Творительный падеж";
    Loct = "loct", Case => "Предложный падеж";
    Voct = "voct", Case => "Звательный падеж";
    Gen1 = "gen1", Case => "Первый родительный падеж";
    Gen2 = "gen2", Case => r#"Второй (частичный) родительный падеж, например «чаю» в «выпить чаю»"#;
    Acc2 = "acc2", Case => "Второй винительный падеж";
    Loc1 = "loc1", Case => "Первый предложный падеж";
    Loc2 = "loc2", Case => r#"Второй предложный (местный) падеж, например «лесу» в «гулять в лесу»"#;
    Abbr = "Abbr" => "Аббревиатура";
    Name = "Name" => "Имя";
    Surn = "Surn" => "Фамилия";
    Patr = "Patr" => "Отчество";
    Geox = "Geox" => "Географическое название (топоним)";
    Orgn = "Orgn" => "Организация";
    Trad = "Trad" => "Торговая марка";
    Subx = "Subx" => "Может употребляться как существительное";
    Supr = "Supr" => "Превосходная степень";
    Qual = "Qual" => "Качественное прилагательное";
    Apro = "Apro" => "Местоименное прилагательное";
    Anum = "Anum" => "Порядковое числительное";
    Poss = "Poss" => "Притяжательное прилагательное";
    VEy = "V-ey" => "Форма на -ею";
    VOy = "V-oy" => "Форма на -ою";
    Cmp2 = "Cmp2" => "Сравнительная степень с приставкой по-, например «посильнее»";
    VEj = "V-ej" => r#"Сравнительная степень на -ей, например «сильней»"#;
    Perf = "perf", Aspect => "Совершенный вид";
    Impf = "impf", Aspect => "Несовершенный вид";
    Tran = "tran", Transitivity => "Переходный";
    Intr = "intr", Transitivity => "Непереходный";
    Impe = "Impe" => "Безличный";
    Impx = "Impx" => "Возможно безличное употребление";
    Mult = "Mult" => "Многократный";
    Refl = "Refl" => "Возвратный";
    Per1 = "1per", Person => "Первое лицо";
    Per2 = "2per", Person => "Второе лицо";
    Per3 = "3per", Person => "Третье лицо";
    Pres = "pres", Tense => "Настоящее время";
    Past = "past", Tense => "Прошедшее время";
    Futr = "futr", Tense => "Будущее время";
    Indc = "indc", Mood => "Изъявительное наклонение";
    Impr = "impr", Mood => "Повелительное наклонение";
    Incl = "incl", Involvement => r#"Побуждение к действию, в котором участвует говорящий, например «идёмте»"#;
    Excl = "excl", Involvement => r#"Побуждение к действию без участия говорящего, например «идите»"#;
    Actv = "actv", Voice => "Действительный залог";
    Pssv = "pssv", Voice => "Страдательный залог";
    Infr = "Infr" => "Разговорное";
    Slng = "Slng" => "Жаргонное";
    Arch = "Arch" => "Устаревшее";
    Litr = "Litr" => "Литературный вариант";
    Erro = "Erro" => "Опечатка";
    Dist = "Dist" => "Искажение";
    Ques = "Ques" => "Вопросительное";
    Dmns = "Dmns" => "Указательное";
    Prnt = "Prnt" => "Вводное слово";
    VBe = "V-be" => "Форма на -ье";
    VEn = "V-en" => "Форма на -енен";
    VIe = "V-ie" => "Вариант с «и» («веселие», «твердостию») или отчество с «ие»";
    VBi = "V-bi" => "Форма на -ьи";
    Fimp = "Fimp" => "Деепричастие от глагола несовершенного вида";
    Prdx = "Prdx" => r#"Может обозначать состояние, как «холодно» в предложении «Мне холодно»"#;
    Coun = "Coun" => "Особая форма слова для сочетаний с числом";
    Coll = "Coll" => "Собирательное числительное";
    VSh = "V-sh" => "Деепричастие на -ши";
    AfP = "Af-p" => "Форма после предлога";
    Inmx = "Inmx" => "Может употребляться как одушевленное и как неодушевленное существительное";
    Vpre = "Vpre" => r#"Вариант предлога, например «со» или «подо»"#;
    Anph = "Anph" => "Местоимение, которое отсылает к уже упомянутому лицу или предмету (анафорическое)";
    Init = "Init" => "Инициал";
    Adjx = "Adjx" => "Может выступать в роли прилагательного";
    Hypo = "Hypo" => r#"Гипотетическая форма слова, например «победю» или «асфальтовее»"#;
    Latn = "LATN", Pos => r#"Запись латиницей, например «hello»"#;
    Pnct = "PNCT", Pos => "Пунктуация";
    Numb = "NUMB", Pos => "Число, записанное цифрами";
    Intg = "intg" => "Целое число";
    Real = "real" => "Дробное число";
    Romn = "ROMN", Pos => "Число, записанное римскими цифрами";
    Unkn = "UNKN", Pos => "Анализатору не удалось определить грамматические признаки";
}

impl Grammeme {
    #[inline]
    pub(crate) fn from_index(index: u32) -> Option<Grammeme> {
        Grammeme::ALL.get(index as usize).copied()
    }

    // Приводит особые падежи к основным для сравнения разборов.
    pub(crate) fn fix_rare_case(self) -> Grammeme {
        match self {
            Grammeme::Gen1 | Grammeme::Gen2 => Grammeme::Gent,
            Grammeme::Acc2 => Grammeme::Accs,
            Grammeme::Loc1 | Grammeme::Loc2 => Grammeme::Loct,
            Grammeme::Voct => Grammeme::Nomn,
            other => other,
        }
    }
}

impl fmt::Display for Grammeme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Набор грамматических признаков без повторов.
///
/// В одном наборе могут быть взаимоисключающие признаки, например единственное и множественное число.
/// Методы [`with`](Self::with) и [`without`](Self::without) возвращают новый набор.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GrammemeSet(u128);

impl GrammemeSet {
    /// Пустой набор.
    pub const EMPTY: GrammemeSet = GrammemeSet(0);

    /// Набор из одной граммемы.
    #[inline]
    pub const fn single(grammeme: Grammeme) -> GrammemeSet {
        GrammemeSet(1u128 << (grammeme as u8))
    }

    /// Проверяет наличие граммемы.
    #[inline]
    pub const fn contains(self, grammeme: Grammeme) -> bool {
        self.intersects(GrammemeSet::single(grammeme))
    }

    /// Проверяет, входят ли в этот набор все признаки из `other`.
    #[inline]
    pub const fn contains_all(self, other: GrammemeSet) -> bool {
        self.0 & other.0 == other.0
    }

    /// Проверяет, есть ли у наборов хотя бы один общий признак.
    #[inline]
    pub const fn intersects(self, other: GrammemeSet) -> bool {
        self.0 & other.0 != 0
    }

    /// Добавляет граммему.
    #[inline]
    pub const fn with(self, grammeme: Grammeme) -> GrammemeSet {
        self.union(GrammemeSet::single(grammeme))
    }

    /// Убирает граммему.
    #[inline]
    pub const fn without(self, grammeme: Grammeme) -> GrammemeSet {
        self.difference(GrammemeSet::single(grammeme))
    }

    /// Объединяет наборы.
    #[inline]
    pub const fn union(self, other: GrammemeSet) -> GrammemeSet {
        GrammemeSet(self.0 | other.0)
    }

    /// Возвращает признаки, которые есть в обоих наборах.
    #[inline]
    pub const fn intersection(self, other: GrammemeSet) -> GrammemeSet {
        GrammemeSet(self.0 & other.0)
    }

    /// Возвращает признаки этого набора, которые отсутствуют в `other`.
    #[inline]
    pub const fn difference(self, other: GrammemeSet) -> GrammemeSet {
        GrammemeSet(self.0 & !other.0)
    }

    // Признаки, которые есть ровно в одном из двух наборов.
    pub(crate) const fn symmetric_difference(self, other: GrammemeSet) -> GrammemeSet {
        GrammemeSet(self.0 ^ other.0)
    }

    /// Возвращает число граммем.
    #[inline]
    pub const fn len(self) -> u32 {
        self.0.count_ones()
    }

    /// Проверяет, пуст ли набор.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Перебирает признаки набора в порядке [`Grammeme::ALL`].
    #[inline]
    pub fn iter(self) -> impl Iterator<Item = Grammeme> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let index = bits.trailing_zeros();
            // Младший установленный бит соответствует граммеме, которую возвращаем сейчас.
            bits &= bits - 1;
            Grammeme::from_index(index)
        })
    }

    /// Возвращает первый признак указанной категории в порядке [`Grammeme::ALL`].
    /// Если в наборе нет признака этой категории, возвращает `None`.
    pub fn of_category(self, category: Category) -> Option<Grammeme> {
        self.intersection(category.grammemes()).iter().next()
    }

    // Возвращает несовместимые граммемы той же категории.
    pub(crate) fn incompatible_with(grammeme: Grammeme) -> GrammemeSet {
        grammeme.category().map_or(Self::EMPTY, |category| {
            category.grammemes().without(grammeme)
        })
    }
}

impl fmt::Debug for GrammemeSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl FromIterator<Grammeme> for GrammemeSet {
    fn from_iter<T: IntoIterator<Item = Grammeme>>(iter: T) -> Self {
        let mut set = GrammemeSet::EMPTY;
        for grammeme in iter {
            set = set.with(grammeme);
        }
        set
    }
}

/// Один из шести основных падежей русского языка.
///
/// Передайте падеж в [`FioParse::inflect`](crate::FioParse::inflect),
/// чтобы получить нужную форму ФИО. Для отдельного слова [`Parse::inflect`](crate::Parse::inflect)
/// принимает падеж в виде [`Grammeme`], например [`Grammeme::Gent`].
///
/// | Вариант | Падеж | Вопрос | Пример |
/// |---|---|---|---|
/// | [`Nomn`](Self::Nomn) | именительный | кто? что? | стол |
/// | [`Gent`](Self::Gent) | родительный | кого? чего? | стола |
/// | [`Datv`](Self::Datv) | дательный | кому? чему? | столу |
/// | [`Accs`](Self::Accs) | винительный | кого? что? | стол |
/// | [`Ablt`](Self::Ablt) | творительный | кем? чем? | столом |
/// | [`Loct`](Self::Loct) | предложный | о ком? о чем? | столе |
///
/// Строковые коды падежей пишутся строчными латинскими буквами.
///
/// ```
/// use rusmorph::Case;
///
/// assert_eq!("gent".parse::<Case>()?, Case::Gent);
/// assert_eq!(Case::Gent.to_string(), "gent");
/// # Ok::<(), rusmorph::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// Именительный
    Nomn,
    /// Родительный
    Gent,
    /// Дательный
    Datv,
    /// Винительный
    Accs,
    /// Творительный
    Ablt,
    /// Предложный
    Loct,
}

impl Case {
    /// Все шесть падежей в порядке, указанном в таблице [`Case`].
    pub const ALL: [Case; 6] = [
        Case::Nomn,
        Case::Gent,
        Case::Datv,
        Case::Accs,
        Case::Ablt,
        Case::Loct,
    ];

    /// Возвращает граммему падежа.
    pub(crate) fn grammeme(self) -> Grammeme {
        match self {
            Case::Nomn => Grammeme::Nomn,
            Case::Gent => Grammeme::Gent,
            Case::Datv => Grammeme::Datv,
            Case::Accs => Grammeme::Accs,
            Case::Ablt => Grammeme::Ablt,
            Case::Loct => Grammeme::Loct,
        }
    }

    /// Возвращает строковый код падежа, например `"gent"` для родительного.
    pub fn as_str(self) -> &'static str {
        self.grammeme().name()
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for Case {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Case {
    type Err = crate::Error;

    /// Ищет падеж по точному строковому коду, например `"gent"`.
    fn from_str(text: &str) -> Result<Case, crate::Error> {
        Case::ALL
            .into_iter()
            .find(|case| case.as_str() == text)
            .ok_or_else(|| crate::Error::InvalidInput(format!("неизвестный падеж: {text}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_masks_follow_grammeme_declarations() {
        for &grammeme in Grammeme::ALL {
            let incompatible = GrammemeSet::incompatible_with(grammeme);
            let Some(category) = grammeme.category() else {
                assert!(incompatible.is_empty(), "{grammeme}");
                continue;
            };
            let expected: GrammemeSet = Grammeme::ALL
                .iter()
                .copied()
                .filter(|other| other.category() == Some(category))
                .collect();
            assert_eq!(incompatible, expected.without(grammeme));
            assert_eq!(
                GrammemeSet::single(grammeme).of_category(category),
                Some(grammeme)
            );
            assert_eq!(expected.of_category(category), expected.iter().next());
        }
    }
}
