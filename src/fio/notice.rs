use std::fmt;

/// Причина уведомления при разборе или склонении ФИО.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NoticeKind {
    /// Анализатор не смог просклонять эту часть ФИО и сохранил ее написание.
    WordUnchanged,
    /// Анализатор подобрал форму по окончанию слова.
    HeuristicEnding,
    /// Пол неизвестен, а хотя бы одна падежная форма ФИО от него зависит.
    GenderUnknown,
    /// Хотя бы одна часть ФИО указывает на пол, отличный от заданного.
    GenderHintConflict,
    /// Части ФИО указывают на разный пол.
    GenderMismatch,
    /// Анализатор выбрал роль слова по косвенным признакам, например счел его фамилией.
    LayoutGuessed,
}

impl NoticeKind {
    /// Возвращает код уведомления, например `"gender_unknown"`.
    pub fn code(self) -> &'static str {
        match self {
            Self::WordUnchanged => "word_unchanged",
            Self::HeuristicEnding => "heuristic_ending",
            Self::GenderUnknown => "gender_unknown",
            Self::GenderHintConflict => "gender_hint_conflict",
            Self::GenderMismatch => "gender_mismatch",
            Self::LayoutGuessed => "layout_guessed",
        }
    }

    /// Возвращает краткое пояснение на русском языке.
    pub fn message(self) -> &'static str {
        match self {
            Self::WordUnchanged => {
                "не удалось подобрать падежную форму, сохранено исходное написание"
            }
            Self::HeuristicEnding => "форма подобрана по окончанию слова",
            Self::GenderUnknown => "пол неизвестен, а от него зависит склонение",
            Self::GenderHintConflict => "одна из частей ФИО не согласуется с указанным полом",
            Self::GenderMismatch => "части ФИО указывают на разный пол",
            Self::LayoutGuessed => "не удалось уверенно определить, имя это, фамилия или отчество",
        }
    }
}

impl fmt::Display for NoticeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Уведомление с указанием фрагмента ФИО, к которому оно относится.
/// Может содержать другие варианты склонения.
///
/// В родительном падеже "Женя Бондарчук" дает "Жени Бондарчука" для мужчины
/// и "Жени Бондарчук" для женщины. Если пол неизвестен, проверьте выбранную форму
/// в [`FioForm::value`] и другие варианты в [`alternatives`](Self::alternatives).
/// Чтобы вывести текст уведомления целиком, используйте `println!("{notice}")`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Notice {
    /// Вид уведомления.
    pub kind: NoticeKind,
    /// Фрагмент записи, к которому относится уведомление, или ФИО целиком.
    pub fragment: String,
    /// Другие варианты полного ФИО в том же падеже.
    pub alternatives: Vec<String>,
}

impl Notice {
    /// Создает уведомление без дополнительных вариантов ФИО.
    pub(crate) fn new(kind: NoticeKind, fragment: impl Into<String>) -> Notice {
        Notice {
            kind,
            fragment: fragment.into(),
            alternatives: Vec::new(),
        }
    }
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.fragment.is_empty() {
            write!(f, "\"{}\": ", self.fragment)?;
        }
        f.write_str(self.kind.message())?;
        if let Some((first, rest)) = self.alternatives.split_first() {
            write!(f, "; возможно: \"{first}\"")?;
            for alternative in rest {
                write!(f, ", \"{alternative}\"")?;
            }
        }
        Ok(())
    }
}

/// ФИО в одном падеже и уведомления о том, как анализатор распознал и просклонял его части.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FioForm {
    /// ФИО в выбранном падеже. Регистр и порядок частей сохраняются.
    pub value: String,
    /// Уведомления о распознавании ФИО и склонении в этом падеже.
    /// Другие варианты формы находятся в [`Notice::alternatives`].
    pub notices: Vec<Notice>,
}

impl FioForm {
    pub(crate) fn new(value: String) -> Self {
        Self {
            value,
            notices: Vec::new(),
        }
    }

    pub(crate) fn map_value(mut self, convert: impl FnOnce(String) -> String) -> Self {
        self.value = convert(self.value);
        self
    }

    // Для каждой формы после первой выбирает разделитель по ее позиции в исходном ФИО.
    pub(crate) fn join(
        forms: impl IntoIterator<Item = Self>,
        separator_before: impl Fn(usize) -> &'static str,
    ) -> Self {
        let mut forms = forms.into_iter().enumerate();
        let Some((_, mut joined)) = forms.next() else {
            return Self::new(String::new());
        };
        for (index, form) in forms {
            joined.value.push_str(separator_before(index));
            joined.value.push_str(&form.value);
            joined.push_notices(form.notices);
        }
        joined
    }

    pub(crate) fn push_notice(&mut self, notice: Notice) {
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
    }

    pub(crate) fn push_notices(&mut self, notices: impl IntoIterator<Item = Notice>) {
        for notice in notices {
            self.push_notice(notice);
        }
    }
}
