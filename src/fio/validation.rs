use super::text::is_initials;
use super::{Error, MAX_FIO_CHARS, Part};

pub(super) fn validate_text(text: &str) -> Result<(), Error> {
    if text.chars().nth(MAX_FIO_CHARS).is_some() {
        return Err(Error::Fio(format!("длина больше {MAX_FIO_CHARS} символов")));
    }
    validate_content(text)
}

fn validate_content(text: &str) -> Result<(), Error> {
    if text.chars().any(char::is_control) {
        return Err(Error::Fio("управляющий символ".into()));
    }
    if text.trim().is_empty() {
        return Err(Error::Empty);
    }
    if !text.split_whitespace().all(valid_word) {
        return Err(Error::Fio(
            "ожидались буквы, инициалы, дефис или апостроф".into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_parts(parts: &[Part]) -> Result<Vec<Part>, Error> {
    if parts.is_empty() {
        return Err(Error::Empty);
    }
    // Длину проверяем до нормализации пробелов. Между соседними частями учитываем один пробел.
    let separators = parts.len() - 1;
    let chars = parts.iter().flat_map(|part| part.text.chars());
    if parts.len() > 3 || separators + chars.take(MAX_FIO_CHARS + 1).count() > MAX_FIO_CHARS {
        return Err(Error::PartsTooLarge);
    }
    for (index, part) in parts.iter().enumerate() {
        validate_content(&part.text)?;
        if parts[..index].iter().any(|prior| prior.kind == part.kind) {
            return Err(Error::Fio("роль части ФИО указана повторно".into()));
        }
    }
    let mut parts = parts.to_vec();
    for part in &mut parts {
        if part.text.contains(char::is_whitespace) {
            part.text = part.text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    Ok(parts)
}

fn valid_word(word: &str) -> bool {
    // Среди комбинируемых знаков есть символы, для которых is_alphabetic() возвращает true.
    if word.chars().any(|c| ('\u{0300}'..='\u{036f}').contains(&c)) {
        return false;
    }
    let mut letters = word.chars().filter(|c| c.is_alphabetic());
    if let Some(first) = letters.next() {
        let first_is_cyrillic = is_cyrillic(first);
        if letters.any(|c| is_cyrillic(c) != first_is_cyrillic) {
            return false;
        }
    }
    word.split(['-', '\'', '\u{2019}']).all(|piece| {
        !piece.is_empty() && (is_initials(piece) || piece.chars().all(char::is_alphabetic))
    })
}

fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{052f}' | '\u{1c80}'..='\u{1c8f}' | '\u{1d2b}' | '\u{1d78}'
        | '\u{2de0}'..='\u{2dff}' | '\u{a640}'..='\u{a69f}' | '\u{1e030}'..='\u{1e08f}')
}

#[cfg(test)]
mod tests {
    use crate::Case;
    use crate::fio::{Error, Fio, Gender, Part, PartKind};

    #[test]
    fn parse_fio_checks_raw_parts_size_before_normalization() {
        let morph = crate::analyzer().unwrap();
        let mut parts = vec![
            Part::new(PartKind::Surname, format!("{:>289}", "Ким")),
            Part::new(PartKind::FirstName, "Иван"),
            Part::new(PartKind::Patronymic, "Ильич"),
        ];
        // Вместе с двумя пробелами между частями получается ровно 300 символов.
        let parsed = morph.parse_fio(crate::FioInput::parts(&parts)).unwrap();
        assert_eq!(parsed.parts()[0].text, "Ким");

        let size_error = "ФИО должно содержать не более трех частей и 300 символов";
        parts[0].text.push(' ');
        assert!(matches!(
            morph.parse_fio(crate::FioInput::parts(&parts)),
            Err(crate::Error::InvalidInput(message)) if message == size_error
        ));

        parts[0].text = "Ким".into();
        parts.push(Part::new(PartKind::Surname, "Ли"));
        assert!(matches!(
            morph.parse_fio(crate::FioInput::parts(&parts)),
            Err(crate::Error::InvalidInput(message)) if message == size_error
        ));
    }

    #[test]
    fn cyrillic_and_latin_names() {
        let morph = crate::analyzer().unwrap();
        for name in ["Éлена", "Мéрия", "Иḿя", "М.É."] {
            assert!(
                matches!(morph.parse_fio(name), Err(crate::Error::InvalidInput(_))),
                "{name}"
            );
        }
        for name in ["Émile", "Мария", "Іван", "И. И."] {
            assert!(morph.parse_fio(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn explicit_parts_are_validated_before_analysis() {
        let m = crate::analyzer::test_support::dictionary();
        assert!(matches!(
            Fio::from_parts(m, &[], Gender::Unknown),
            Err(Error::Empty)
        ));
        for text in ["", "   "] {
            assert!(matches!(
                Fio::from_parts(m, &[Part::new(PartKind::FirstName, text)], Gender::Unknown),
                Err(Error::Empty)
            ));
        }
        for text in [
            "Иван\nИванов",
            "Иван\0",
            "Иван1",
            "Анна--Мария",
            "Mария",
            "Е\u{301}ва",
        ] {
            assert!(
                matches!(
                    Fio::from_parts(m, &[Part::new(PartKind::FirstName, text)], Gender::Unknown),
                    Err(Error::Fio(_))
                ),
                "{text:?}"
            );
        }
        let repeated = [
            Part::new(PartKind::FirstName, "Анна"),
            Part::new(PartKind::FirstName, "Мария"),
        ];
        assert!(matches!(
            Fio::from_parts(m, &repeated, Gender::Unknown),
            Err(Error::Fio(_))
        ));
        assert_eq!(
            Fio::from_parts(
                m,
                &[Part::new(PartKind::Surname, "  де   Голль ")],
                Gender::Male
            )
            .unwrap()
            .inflect(m, Case::Gent)
            .unwrap()
            .value,
            "де Голля"
        );
    }
}
