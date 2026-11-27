use std::fmt;

use crate::analyzer::{Analyzer, MAX_SUGGEST_DISTANCE};
use crate::dict::key::{SmallBuf, WordKey, short_lookup_bytes};
use crate::fio::Fio;
use crate::limits::{LimitError, Limits};
use crate::{FioForm, Gender, Part};

mod word_forms;

/// Хранит значения для шести основных падежей в отдельных полях.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cases<T> {
    /// Именительный падеж (кто? что?)
    pub nominative: T,
    /// Родительный падеж (кого? чего?)
    pub genitive: T,
    /// Дательный падеж (кому? чему?)
    pub dative: T,
    /// Винительный падеж (кого? что?)
    pub accusative: T,
    /// Творительный падеж (кем? чем?)
    pub instrumental: T,
    /// Предложный падеж (о ком? о чем?)
    pub prepositional: T,
}

impl<T> Cases<T> {
    /// Возвращает значение для выбранного падежа.
    pub fn get(&self, case: crate::Case) -> &T {
        self.values()[case.index()]
    }

    fn values(&self) -> [&T; 6] {
        [
            &self.nominative,
            &self.genitive,
            &self.dative,
            &self.accusative,
            &self.instrumental,
            &self.prepositional,
        ]
    }

    fn from_array(
        [
            nominative,
            genitive,
            dative,
            accusative,
            instrumental,
            prepositional,
        ]: [T; 6],
    ) -> Self {
        Self {
            nominative,
            genitive,
            dative,
            accusative,
            instrumental,
            prepositional,
        }
    }
}

/// Варианты склонения слова, сгруппированные по числу.
///
/// Выбирайте вариант отдельно для каждого числа. Индексы одного разбора
/// в `singular` и `plural` могут различаться.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WordForms {
    /// Варианты склонения в единственном числе.
    pub singular: Vec<WordVariant>,
    /// Варианты склонения во множественном числе.
    pub plural: Vec<WordVariant>,
}

/// Начальная форма слова и его падежные формы для одного варианта склонения
/// в единственном или множественном числе.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WordVariant {
    /// Начальная форма. Например, "дитя" для таблицы с формами "дети" и "детей".
    pub normal_form: String,
    /// По одной форме на падеж или `None`, если формы в этом числе нет.
    pub forms: Cases<Option<String>>,
    /// `true`, если хотя бы один разбор, по которому построена таблица, найден в словаре.
    pub is_known: bool,
}

/// Формы ФИО для всех шести падежей, распознанные части ФИО и пол, учтенный при склонении.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FioForms {
    /// Полное ФИО и уведомления для каждого падежа.
    pub forms: Cases<FioForm>,
    /// Пол, указанный при вводе ФИО или определенный анализатором.
    pub gender: Gender,
    /// Части ФИО в исходном порядке. Между словами в составной части остается один пробел.
    pub parts: Vec<Part>,
}

/// Результат разбора ФИО. Позволяет узнать, как анализатор распознал каждую часть,
/// и получить ФИО в нужном падеже.
///
/// Для одного падежа вызовите [`inflect`](Self::inflect), для всех шести -
/// [`all_cases`](Self::all_cases). Результат хранит ссылку на анализатор.
#[derive(Debug)]
pub struct FioParse<'a> {
    morph: &'a Analyzer,
    inner: Fio,
}

impl FioParse<'_> {
    /// Части ФИО в исходном порядке. Между словами в составной части остается один пробел.
    pub fn parts(&self) -> &[Part] {
        self.inner.parts()
    }

    /// Пол, указанный при вводе ФИО или определенный анализатором.
    pub fn gender(&self) -> Gender {
        self.inner.gender()
    }

    /// Уведомления о распознавании частей ФИО и определении пола.
    /// Уведомления для отдельного падежа доступны через [`FioForm::notices`].
    pub fn notices(&self) -> &[crate::Notice] {
        self.inner.notices()
    }

    /// Возвращает ФИО в выбранном падеже и сопутствующие уведомления.
    pub fn inflect(&self, case: crate::Case) -> Result<FioForm, Error> {
        Ok(self.inner.inflect(self.morph, case)?)
    }

    /// Возвращает шесть падежных форм ФИО, пол и список распознанных частей.
    pub fn all_cases(&self) -> Result<FioForms, Error> {
        Ok(FioForms {
            forms: Cases::from_array(self.inner.all_cases(self.morph)?),
            gender: self.gender(),
            parts: self.parts().to_vec(),
        })
    }

    fn into_forms(self) -> Result<FioForms, Error> {
        Ok(FioForms {
            forms: Cases::from_array(self.inner.all_cases(self.morph)?),
            gender: self.inner.gender(),
            parts: self.inner.into_parts(),
        })
    }
}

/// ФИО в именительном падеже. Можно передать одной строкой или отдельно указать
/// фамилию, имя и отчество.
///
/// Если роли частей известны, задайте их через [`Self::parts`] перед вызовом
/// [`MorphAnalyzer::inflect_fio`]. В примере "Любовь" - фамилия.
///
/// ```
/// use rusmorph::{FioInput, Part, PartKind};
/// let morph = rusmorph::analyzer()?;
/// let parts = [
///     Part::new(PartKind::Surname, "Любовь"),
///     Part::new(PartKind::FirstName, "Мария"),
/// ];
/// let fio = morph.inflect_fio(FioInput::parts(&parts))?;
/// assert_eq!(fio.forms.genitive.value, "Любовь Марии");
/// # Ok::<(), rusmorph::Error>(())
/// ```
#[derive(Debug, Clone, Copy)]
pub struct FioInput<'a> {
    source: FioSource<'a>,
    gender: Gender,
}

#[derive(Debug, Clone, Copy)]
enum FioSource<'a> {
    Text(&'a str),
    Parts(&'a [Part]),
}

impl<'a> FioInput<'a> {
    /// Передайте от одной до трех частей ФИО в исходном порядке.
    /// Каждую роль можно указать один раз.
    pub fn parts(parts: &'a [Part]) -> Self {
        Self {
            source: FioSource::Parts(parts),
            gender: Gender::Unknown,
        }
    }

    /// Задает пол для склонения. Передайте [`Gender::Unknown`], чтобы анализатор определил его сам.
    /// Если признаки ФИО указывают на другой пол, в результате появится
    /// [уведомление о расхождении](crate::NoticeKind::GenderHintConflict).
    pub fn with_gender(mut self, gender: Gender) -> Self {
        self.gender = gender;
        self
    }
}

impl<'a> From<&'a str> for FioInput<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            source: FioSource::Text(text),
            gender: Gender::Unknown,
        }
    }
}

impl<'a> From<&'a String> for FioInput<'a> {
    fn from(text: &'a String) -> Self {
        Self::from(text.as_str())
    }
}

/// Ошибка при создании анализатора или обработке запроса.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Не удалось загрузить встроенный словарь или базу имен.
    Initialization(crate::InitializationError),
    /// Ввод пуст или состоит только из пробельных символов.
    Empty,
    /// Недопустимый ввод или параметры операции.
    InvalidInput(String),
    /// Превышен один из лимитов анализа. Метод завершился без частичного результата.
    Limit(LimitError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Initialization(error) => error.fmt(f),
            Self::Empty => f.write_str("пустой ввод"),
            Self::InvalidInput(message) => f.write_str(message),
            Self::Limit(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Initialization(error) => Some(error),
            Self::Limit(error) => Some(error),
            Self::Empty | Self::InvalidInput(_) => None,
        }
    }
}

impl From<LimitError> for Error {
    fn from(error: LimitError) -> Self {
        Self::Limit(error)
    }
}

impl From<crate::fio::Error> for Error {
    fn from(error: crate::fio::Error) -> Self {
        match error {
            crate::fio::Error::Empty => Self::Empty,
            crate::fio::Error::Limit(error) => Self::Limit(error),
            other => Self::InvalidInput(other.to_string()),
        }
    }
}

/// Анализатор русских слов и ФИО.
///
/// Создайте его через [`analyzer()`]. Один экземпляр можно использовать из нескольких потоков.
///
/// - [`inflect_word`](Self::inflect_word) принимает слово в любом падеже и возвращает
///   [таблицы склонения в единственном и множественном числе](WordForms).
/// - [`inflect_fio`](Self::inflect_fio) принимает ФИО в именительном падеже
///   и возвращает [шесть форм полного ФИО](FioForms).
/// - [`normal_forms`](Self::normal_forms) находит начальные формы,
///   [`word_is_known`](Self::word_is_known) проверяет наличие слова в словаре.
/// - [`parse`](Self::parse) возвращает варианты разбора слова. Для выбранного разбора
///   [`inflect`](crate::Parse::inflect) подбирает форму по признакам,
///   [`lexeme`](crate::Parse::lexeme) перечисляет все формы, а
///   [`make_agree_with_number`](crate::Parse::make_agree_with_number) согласует слово с числом.
/// - [`parse_fio`](Self::parse_fio) распознает части ФИО и определяет пол.
///   Затем можно запросить [один падеж](FioParse::inflect) или [все шесть](FioParse::all_cases).
/// - [`suggest`](Self::suggest) предлагает исправления опечаток.
///   [`suggest_with_options`](Self::suggest_with_options) позволяет задать максимум правок
///   и ограничить список результатов.
#[derive(Debug)]
pub struct MorphAnalyzer {
    inner: Analyzer,
}

/// Ограничения на число правок в слове и количество предлагаемых вариантов.
///
/// По умолчанию действуют те же правила, что у [`MorphAnalyzer::suggest`].
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct SuggestOptions {
    /// Максимальное число правок (от 0 до 3). Например, для исправления "стлом" на "столом"
    /// достаточно одной вставки. При `Some(0)` возможны только точные совпадения,
    /// при `None` порог зависит от длины слова.
    pub max_distance: Option<usize>,
    /// Максимальное число вариантов после сортировки. При `None` возвращаются все найденные
    /// варианты, при `Some(0)` - пустой список.
    pub limit: Option<usize>,
}

/// Создает анализатор для разбора русских слов и склонения ФИО.
///
/// Создайте [`MorphAnalyzer`] один раз и используйте его для последующих вызовов.
///
/// Возвращает [`Error::Initialization`], если не удалось загрузить встроенный словарь или базу имен.
pub fn analyzer() -> Result<MorphAnalyzer, Error> {
    crate::analyzer::analyzer()
        .map(|inner| MorphAnalyzer { inner })
        .map_err(Error::Initialization)
}

impl MorphAnalyzer {
    /// Возвращает возможные разборы слова. В каждом разборе есть
    /// [начальная форма](crate::Parse::normal_form) и [грамматические признаки](crate::Parse::tag).
    ///
    /// Обычно первыми идут варианты с более высокой [оценкой](crate::Parse::score). Подходящий
    /// по смыслу вариант выбирайте по контексту. Например, "стали" может быть формой
    /// глагола "стать" или существительного "сталь".
    ///
    /// Для незнакомых слов анализатор ищет подходящие образцы в словаре. Если определить
    /// грамматические признаки не удалось, возвращает разбор с признаком `UNKN`.
    /// Результаты ссылаются только на анализатор. Исходную строку можно освободить сразу после вызова.
    /// Ограничения ввода описаны в [`Self::inflect_word`].
    ///
    /// ```
    /// use rusmorph::Grammeme as G;
    /// let morph = rusmorph::analyzer()?;
    /// let parses = morph.parse("стали")?;
    /// let steel = parses.iter().find(|p| p.normal_form() == "сталь").unwrap();
    /// assert!(steel.tag().contains(G::Noun));
    /// assert_eq!(steel.inflect(&[G::Sing, G::Ablt])?.unwrap().word(), "сталью");
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    pub fn parse(&self, word: &str) -> Result<Vec<crate::Parse<'_>>, Error> {
        // При построении короткого ключа уже проверяются длина исходной строки
        // и допустимость ее символов.
        if let Some(key) = WordKey::try_short_token(word) {
            return Ok(Limits::default().run(|| self.inner.parse_dictionary_key_raw(word, &key))?);
        }
        let mut lower = [0; SmallBuf::INLINE_CAPACITY];
        if let Some(key) = WordKey::try_folded_short_token(word, &mut lower) {
            return Ok(Limits::default().run(|| self.inner.parse_dictionary_key_raw(word, &key))?);
        }
        validate_word(word)?;
        Ok(Limits::default().run(|| self.inner.parse_raw(word))?)
    }

    /// Возвращает список возможных начальных форм слова без повторов.
    /// Например, для "друзья" вернет `["друг"]`.
    ///
    /// Формы идут в порядке разборов [`Self::parse`]. Для незнакомых слов анализатор
    /// подбирает начальные формы по словарным образцам. У разбора `UNKN` начальная форма
    /// совпадает со словом в нижнем регистре.
    /// Требования к вводу и лимиты те же, что у [`Self::inflect_word`].
    pub fn normal_forms(&self, word: &str) -> Result<Vec<String>, Error> {
        let mut parses = self.parse(word)?.into_iter();
        let Some(first) = parses
            .next()
            .map(|parse| parse.normal_form_text().into_owned())
        else {
            return Ok(Vec::new());
        };
        // Если все разборы дают одну лемму, выделяем в результате место только для нее.
        let Some(second) = parses.find_map(|parse| {
            let lemma = parse.normal_form_text();
            (lemma != first).then(|| lemma.into_owned())
        }) else {
            return Ok(vec![first]);
        };
        let mut forms = vec![first, second];
        for parse in parses {
            let lemma = parse.normal_form_text();
            if !forms.iter().any(|form| form == lemma.as_ref()) {
                forms.push(lemma.into_owned());
            }
        }
        Ok(forms)
    }

    /// Возвращает `true`, если слово в переданной форме есть в словаре, и `false`, если его там нет.
    ///
    /// Поиск игнорирует регистр. Для буквы е он проверяет оба словарных написания:
    /// с двумя точками и без них. Если в запросе точки есть, в словаре они тоже обязательны.
    /// Если слова нет в словаре, метод вернет `false`, даже когда [`Self::parse`] подобрал разбор.
    /// Требования к вводу и лимиты те же, что у [`Self::inflect_word`].
    ///
    /// ```
    /// let morph = rusmorph::analyzer()?;
    /// assert!(morph.word_is_known("ЕЛКА")?);
    /// assert!(!morph.word_is_known("т\u{0451}лефон")?);
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    pub fn word_is_known(&self, word: &str) -> Result<bool, Error> {
        let mut buffer = [0; SmallBuf::INLINE_CAPACITY];
        if let Some(bytes) = short_lookup_bytes(word, &mut buffer) {
            // Длина строки в байтах уже проверена. Число символов не превышает число байтов.
            const { assert!(SmallBuf::INLINE_CAPACITY <= crate::limits::MAX_WORD_CHARS) };
            return Ok(Limits::default().run(|| {
                crate::limits::charge(word.len())
                    && self.inner.dictionary().contains_short_word(bytes)
            })?);
        }
        self.lookup_general_word(word)
    }

    // Проверку ввода и нормализацию оставляем за пределами быстрого поиска по короткому ключу.
    #[inline(never)]
    fn lookup_general_word(&self, word: &str) -> Result<bool, Error> {
        validate_word(word)?;
        Ok(Limits::default().run(|| self.inner.word_is_known_raw(word))?)
    }

    /// Принимает слово в любом падеже и возвращает таблицы склонения для единственного
    /// и множественного числа. Если у слова нет формы для какого-либо падежа, в таблице будет `None`.
    ///
    /// В каждой таблице шесть падежей. Все формы записаны в нижнем регистре.
    /// Для "стали" возвращает таблицы для "сталь" и "стать". У "стать", как и
    /// у незнакомого слова без подходящих форм, все поля падежей содержат `None`.
    ///
    /// Для каждого падежа в таблице выбирается одна из возможных форм, например
    /// "мамой" или "мамою". У числительных без грамматического числа, например "пять",
    /// таблицы обоих чисел совпадают.
    ///
    /// Варианты идут в порядке разборов [`Self::parse`]. Если форма зависит от рода или
    /// одушевленности, возможны разные таблицы с одной начальной формой. Например, для
    /// "красивые" в единственном числе возможны таблицы с формами "красивый" и "красивая".
    /// Таблицы объединяются, если совпадают начальная форма и все падежные формы.
    ///
    /// ```
    /// let morph = rusmorph::analyzer()?;
    /// let variants = morph.inflect_word("стали")?;
    /// let steel = variants.singular.iter()
    ///     .find(|variant| variant.normal_form == "сталь")
    ///     .unwrap();
    /// assert_eq!(
    ///     steel.forms.instrumental.as_deref(),
    ///     Some("сталью")
    /// );
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    ///
    /// # Ошибки
    ///
    /// - [`Error::Limit`] - слово длиннее 256 символов (`char`) или превышен другой
    ///   лимит анализа. В этом случае метод завершает работу без частичного результата.
    /// - [`Error::Empty`] - строка пуста или состоит только из пробельных символов.
    /// - [`Error::InvalidInput`] - среди символов слова есть пробельный или управляющий символ.
    pub fn inflect_word(&self, word: &str) -> Result<WordForms, Error> {
        validate_word(word)?;
        Ok(Limits::default().run(|| word_forms::inflect(&self.inner, word))?)
    }

    /// Принимает ФИО в именительном падеже и возвращает его формы для всех шести падежей.
    /// ФИО можно передать строкой или указать роль каждой части через [`FioInput::parts`].
    ///
    /// Допускаются буквы, инициалы, дефисы,
    /// апострофы и пробелы. Метод сохраняет регистр и порядок частей,
    /// а между словами ставит один пробел.
    ///
    /// Если роли частей заданы явно, составное имя склоняется по словам. При вводе строкой
    /// анализатор распознает составные восточноазиатские имена и может склонять
    /// в них только последнее слово.
    ///
    /// По умолчанию анализатор определяет пол по ФИО. Если данных недостаточно,
    /// поле [`gender`](FioForms::gender) содержит [`Gender::Unknown`].
    /// Если пол неизвестен и от него зависит форма ФИО, основной вариант для этого падежа
    /// хранится в `value`. Другие варианты перечислены в поле `alternatives` уведомления из списка `notices`.
    ///
    /// ```
    /// let morph = rusmorph::analyzer()?;
    /// let fio = morph.inflect_fio("Женя Бондарчук")?;
    /// let form = &fio.forms.genitive;
    /// if form.notices.is_empty() {
    ///     println!("{}", form.value);
    /// } else {
    ///     for notice in &form.notices {
    ///         eprintln!("Требуется проверка: {notice}");
    ///     }
    /// }
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    ///
    /// Если пол известен, задайте его через [`FioInput::with_gender`], например
    /// `FioInput::from(text).with_gender(Gender::Female)`.
    ///
    /// # Ошибки
    ///
    /// - [`Error::Empty`] - пустое ФИО.
    /// - [`Error::InvalidInput`] - недопустимые символы, неверно заданные части ФИО
    ///   или длина более 300 символов (`char`).
    /// - [`Error::Limit`] - превышен лимит анализа. Метод завершается без частичного результата.
    pub fn inflect_fio<'a>(&self, input: impl Into<FioInput<'a>>) -> Result<FioForms, Error> {
        Limits::default().run(|| self.parse_fio(input)?.into_forms())?
    }

    /// Принимает ФИО в именительном падеже и возвращает [`FioParse`].
    /// ФИО можно передать строкой или указать роль каждой части через [`FioInput::parts`].
    ///
    /// По результату разбора можно узнать [роль каждой части](FioParse::parts) и [пол](FioParse::gender).
    /// Чтобы позже [получить ФИО в нужном падеже](FioParse::inflect), сохраните анализатор и результат разбора.
    /// Требования к вводу и возможные ошибки те же, что у [`Self::inflect_fio`].
    ///
    /// ```
    /// use rusmorph::{Case, Gender};
    /// let morph = rusmorph::analyzer()?;
    /// let fio = morph.parse_fio("Иванова Мария Петровна")?;
    /// assert_eq!(fio.gender(), Gender::Female);
    /// assert_eq!(fio.inflect(Case::Gent)?.value, "Ивановой Марии Петровны");
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    pub fn parse_fio<'a>(&self, input: impl Into<FioInput<'a>>) -> Result<FioParse<'_>, Error> {
        Limits::default().run(|| {
            let input = input.into();
            let fio = match input.source {
                FioSource::Text(text) => Fio::parse(&self.inner, text, input.gender),
                FioSource::Parts(parts) => Fio::from_parts(&self.inner, parts, input.gender),
            }?;
            Ok(FioParse {
                morph: &self.inner,
                inner: fio,
            })
        })?
    }

    /// Принимает одно слово и возвращает список вариантов написания из словаря.
    /// Например, для "стлом" предложит "столом".
    ///
    /// Одной правкой считается вставка, удаление или замена буквы либо перестановка
    /// двух соседних букв. До 4 символов включительно допускается одна правка,
    /// от 5 до 8 - две, от 9 - три. Поиск игнорирует регистр. Слово исключается, если
    /// хотя бы одна из его начальных форм входит в список нежелательных.
    /// Список может включать и само слово. Если совпадений нет, список будет пуст.
    ///
    /// Первыми идут слова с наименьшим числом правок. При равенстве выше стоит слово,
    /// для которого нужно меньше вставок и удалений без учета порядка букв.
    /// При совпадении обеих оценок слова сортируются по порядку символов в Unicode.
    /// Частота употребления и контекст предложения на порядок не влияют.
    ///
    /// Поиск и сортировка используют расстояние OSA по символам Rust (`char`).
    /// Один участок слова можно исправить только один раз.
    ///
    /// # Ошибки
    ///
    /// Проверка ввода и ограничения совпадают с [`Self::inflect_word`].
    pub fn suggest(&self, word: &str) -> Result<Vec<String>, Error> {
        self.suggest_with_options(word, SuggestOptions::default())
    }

    /// Принимает слово и [`SuggestOptions`]. Возвращает словарные варианты написания
    /// с учетом заданных ограничений на число правок и количество вариантов.
    ///
    /// Поиск и сортировка работают так же, как в [`Self::suggest`].
    /// Если задать больше трех правок, метод вернет [`Error::InvalidInput`].
    ///
    /// ```
    /// use rusmorph::SuggestOptions;
    /// let morph = rusmorph::analyzer()?;
    /// let mut options = SuggestOptions::default();
    /// options.max_distance = Some(1);
    /// options.limit = Some(3);
    /// let words = morph.suggest_with_options("стлом", options)?;
    /// assert!(words.len() <= 3);
    /// assert!(words.iter().any(|word| word == "столом"));
    /// # Ok::<(), rusmorph::Error>(())
    /// ```
    pub fn suggest_with_options(
        &self,
        word: &str,
        options: SuggestOptions,
    ) -> Result<Vec<String>, Error> {
        validate_word(word)?;
        if options
            .max_distance
            .is_some_and(|distance| distance > MAX_SUGGEST_DISTANCE)
        {
            return Err(Error::InvalidInput(
                "расстояние исправлений должно быть от 0 до 3".into(),
            ));
        }
        Ok(self.inner.suggest(word, options)?)
    }
}

fn validate_word(word: &str) -> Result<(), Error> {
    if crate::limits::word_too_long(word) {
        return Err(Error::Limit(LimitError::WordTooLong));
    }
    if word.trim().is_empty() {
        return Err(Error::Empty);
    }
    if word.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::InvalidInput(
            "ожидалось одно слово без пробелов и управляющих символов".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_prefixes_charge_skipped_rules_before_results() {
        let morph = analyzer().unwrap();
        let parse = |max_work, max_results| {
            Limits {
                max_work,
                max_results,
            }
            .run(|| morph.parse("авиаавтокот").unwrap_or_default().len())
        };
        let mut prefixes: Vec<_> = crate::rules::ANALYZER_PREFIXES
            .rows(&["приставка"], 1)
            .map(|(_, row)| row[0])
            .collect();
        prefixes.sort_by_key(|prefix| std::cmp::Reverse(prefix.len()));
        let examined = |word| prefixes.iter().position(|prefix| *prefix == word).unwrap() + 1;
        // 94 единицы работы до первого результата и 152 за весь разбор приходятся
        // на операции вне списка приставок. Список обходим на двух уровнях.
        let first = 94 + examined("авиа") + examined("авто");
        let total = 152 + 2 * prefixes.len();
        assert_eq!(parse(first - 1, 0), Err(LimitError::WorkLimitExceeded));
        assert_eq!(parse(first, 0), Err(LimitError::ResultLimitExceeded));
        assert_eq!(parse(total - 1, 3), Err(LimitError::WorkLimitExceeded));
        assert_eq!(parse(total, 3), Ok(1));
    }

    #[test]
    fn table_generation_shares_the_outer_result_limit() {
        let morph = analyzer().unwrap();
        for operation in [0, 1] {
            let result = Limits {
                max_results: 2,
                ..Limits::default()
            }
            .run(|| {
                let error = if operation == 0 {
                    morph.inflect_word("стол").unwrap_err()
                } else {
                    morph.inflect_fio("Иван Иванов").unwrap_err()
                };
                assert!(matches!(
                    error,
                    Error::Limit(LimitError::ResultLimitExceeded)
                ));
            });
            assert_eq!(result, Err(LimitError::ResultLimitExceeded));
        }
        assert!(morph.inflect_word("стол").is_ok());
    }

    #[test]
    fn exceeded_limits_reach_all_public_operations() {
        let morph = analyzer().unwrap();
        let parse = morph.parse("стол").unwrap().remove(0);
        let name = "Вячеслав Тихонов";
        let fio = morph.parse_fio(name).unwrap();
        let result = Limits {
            max_work: 0,
            ..Limits::default()
        }
        .run(|| {
            assert!(!crate::limits::charge(1));
            macro_rules! limited {
                ($operation:expr) => {
                    assert!(matches!(
                        $operation,
                        Err(Error::Limit(LimitError::WorkLimitExceeded))
                    ));
                };
            }
            limited!(morph.inflect_word("стол"));
            limited!(morph.inflect_fio("Иван Иванов"));
            limited!(morph.suggest("стол"));
            limited!(morph.parse("стол"));
            limited!(morph.normal_forms("стол"));
            limited!(morph.word_is_known("стол"));
            limited!(morph.parse_fio(name));
            limited!(parse.inflect(&[]));
            limited!(parse.lexeme());
            limited!(parse.normalized());
            limited!(parse.make_agree_with_number(2));
            limited!(fio.inflect(crate::Case::Gent));
            limited!(fio.all_cases());
            limited!(morph.suggest_with_options(
                "стол",
                SuggestOptions {
                    limit: Some(0),
                    ..SuggestOptions::default()
                }
            ));
        });
        assert_eq!(result, Err(LimitError::WorkLimitExceeded));
        assert!(morph.inflect_fio("Иван Иванов").is_ok());
    }

    #[test]
    fn dictionary_spellings_share_the_same_result_limit() {
        let morph = analyzer().unwrap();
        let parses = morph.parse("все").unwrap();
        let exact = parses.iter().filter(|p| p.word() == "все").count();
        let dotted = parses.iter().filter(|p| p.word() == "всё").count();
        assert!(exact > 0 && dotted > 0);
        let parse = |quota| {
            Limits {
                max_results: quota,
                ..Limits::default()
            }
            .run(|| morph.parse("все").unwrap_or_default().len())
        };
        assert_eq!(parse(exact), Err(LimitError::ResultLimitExceeded));
        assert_eq!(
            parse(exact + dotted - 1),
            Err(LimitError::ResultLimitExceeded)
        );
        assert_eq!(parse(exact + dotted), Ok(exact + dotted));
    }

    #[test]
    fn membership_charges_input_and_encoded_key_for_both_cases() {
        let morph = analyzer().unwrap();
        for word in ["кот", "КОТ"] {
            let known = |max_work| {
                Limits {
                    max_work,
                    max_results: 0,
                }
                .run(|| {
                    let answer = morph.word_is_known(word).unwrap_or(false);
                    (answer, crate::limits::remaining_work())
                })
            };
            assert_eq!(known(9), Err(LimitError::WorkLimitExceeded));
            assert_eq!(known(10), Ok((true, 0)));
            assert_eq!(known(11), Ok((true, 1)));
        }
    }

    #[test]
    fn comma_in_an_unknown_word_does_not_start_a_yo_search() {
        let morph = analyzer().unwrap();
        let limits = Limits {
            // Пять байтов во входной строке и четыре байта в словарном ключе.
            max_work: 5 + 4 + 1,
            max_results: 0,
        };
        assert_eq!(
            limits.run(|| morph.word_is_known("а,б").unwrap()),
            Ok(false)
        );
    }
}
