//! Словарь словоформ и база имен, встроенные при компиляции.

pub(crate) static DICT: &[u8] = include_bytes!("../data/ru.dict");
pub(crate) static NAMES: &[u8] = include_bytes!("../data/ru-names.dict");
