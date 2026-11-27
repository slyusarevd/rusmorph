/// Встроенная таблица правил в формате TSV.
#[derive(Clone, Copy)]
pub(crate) struct RulesFile {
    /// Путь к файлу относительно `rules/`. Используется в сообщениях об ошибках.
    pub(crate) name: &'static str,
    pub(crate) text: &'static str,
}

impl RulesFile {
    /// Для каждой строки данных возвращает ее номер в файле и поля, разделенные табуляцией.
    /// Нумерация начинается с единицы и совпадает с номерами строк в файле.
    /// Строки из одних пробелов, пустые строки и строки с `#` в начале пропускаются.
    ///
    /// Неверный заголовок вызывает панику при вызове `rows`, ошибка в строке данных -
    /// когда итератор до нее дойдет.
    pub(crate) fn rows(
        self,
        header: &[&str],
        min_columns: usize,
    ) -> impl Iterator<Item = (usize, Vec<&'static str>)> {
        let max_columns = header.len();
        let mut lines = self
            .text
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line))
            .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'));
        let Some((line_number, first)) = lines.next() else {
            panic!(
                "rules/{}: нет заголовка, ожидается {:?}",
                self.name,
                header.join("\t")
            );
        };
        if !first.split('\t').eq(header.iter().copied()) {
            self.panic_at(
                line_number,
                &format!("заголовок {first:?}, ожидается {:?}", header.join("\t")),
            );
        }

        lines.map(move |(line_number, line)| {
            let columns = self.parse_row(line_number, line, min_columns, max_columns);
            (line_number, columns)
        })
    }

    fn parse_row(
        self,
        line_number: usize,
        line: &'static str,
        min_columns: usize,
        max_columns: usize,
    ) -> Vec<&'static str> {
        let columns: Vec<_> = line.split('\t').collect();
        if !(min_columns..=max_columns).contains(&columns.len()) {
            self.panic_at(
                line_number,
                &format!(
                    "колонок {}, нужно от {min_columns} до {max_columns}: {line:?}",
                    columns.len()
                ),
            );
        }
        for (index, &column) in columns.iter().enumerate() {
            let column_number = index + 1;
            if column.is_empty() {
                self.panic_at(
                    line_number,
                    &format!("колонка {column_number} пустая: {line:?}"),
                );
            }
            if column.trim() != column {
                self.panic_at(
                    line_number,
                    &format!("пробел по краям колонки {column_number}: {line:?}"),
                );
            }
        }
        columns
    }

    /// Вызывает панику и указывает файл, номер строки и причину ошибки.
    pub(crate) fn panic_at(self, line_number: usize, what: &str) -> ! {
        panic!("rules/{}:{line_number}: {what}", self.name)
    }
}

pub(crate) const ANALYZER_PREFIXES: RulesFile = RulesFile {
    name: "analyzer/prefixes.tsv",
    text: include_str!("../rules/analyzer/prefixes.tsv"),
};

pub(crate) const FIO_FALLBACK: RulesFile = RulesFile {
    name: "fio/fallback.tsv",
    text: include_str!("../rules/fio/fallback.tsv"),
};

pub(crate) const FIO_OVERRIDES: RulesFile = RulesFile {
    name: "fio/overrides.tsv",
    text: include_str!("../rules/fio/overrides.tsv"),
};

pub(crate) const FIO_PETROVICH: RulesFile = RulesFile {
    name: "fio/petrovich.tsv",
    text: include_str!("../rules/fio/petrovich.tsv"),
};

pub(crate) const FIO_FIRST_NAME_PRIORITY: RulesFile = RulesFile {
    name: "fio/forenames.tsv",
    text: include_str!("../rules/fio/forenames.tsv"),
};
