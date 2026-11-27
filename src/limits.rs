//! Ограничения на длину слова, объем вычислений и число результатов.
//!
//! При превышении любого лимита запрос завершается ошибкой.

use std::cell::RefCell;
use std::fmt;

/// Максимальная длина слова в символах Rust (`char`).
pub const MAX_WORD_CHARS: usize = 256;

/// Указывает, какое ограничение превышено при анализе (длина слова, объем вычислений или число результатов).
///
/// Эту причину содержит ошибка [`Error::Limit`](crate::Error::Limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LimitError {
    /// В слове больше 256 символов (`word.chars().count()`).
    WordTooLong,
    /// Для обработки запроса потребовалось слишком много вычислений.
    WorkLimitExceeded,
    /// Превышен лимит результатов, включая промежуточные.
    ResultLimitExceeded,
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WordTooLong => "слишком длинное слово",
            Self::WorkLimitExceeded => "превышен лимит вычислений при анализе",
            Self::ResultLimitExceeded => "слишком много результатов анализа",
        })
    }
}

impl std::error::Error for LimitError {}

/// Общие ограничения для одной операции или группы операций анализа.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Максимальный объем вычислений в условных единицах. По умолчанию 50 млн.
    pub max_work: usize,
    /// Лимит результатов за запрос, включая промежуточные. По умолчанию 65 536.
    pub max_results: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_work: 50_000_000,
            max_results: 65_536,
        }
    }
}

struct State {
    remaining: Limits,
    error: Option<LimitError>,
}

thread_local! {
    static CURRENT: RefCell<Option<State>> = const { RefCell::new(None) };
}

struct LimitScope;

impl LimitScope {
    fn enter(limits: &Limits) -> Option<Self> {
        CURRENT.with_borrow_mut(|current| {
            if current.is_some() {
                // Вложенный вызов продолжает расходовать лимиты внешнего.
                return None;
            }
            *current = Some(State {
                remaining: limits.clone(),
                error: None,
            });
            Some(Self)
        })
    }
}

impl Drop for LimitScope {
    fn drop(&mut self) {
        CURRENT.with_borrow_mut(|current| *current = None);
    }
}

impl Limits {
    /// Выполняет функцию с общими лимитами для вызванных ею операций анализа.
    ///
    /// Лимиты действуют в текущем потоке до возврата из функции. Если она возвращает `Future`,
    /// под эти лимиты попадает только работа, выполненная до его возврата.
    /// Вложенные вызовы `run` используют остаток лимитов внешнего вызова.
    ///
    /// # Ошибки
    ///
    /// При превышении лимита возвращает [`LimitError`], отбрасывая результат функции.
    pub fn run<T>(&self, work: impl FnOnce() -> T) -> Result<T, LimitError> {
        let scope = LimitScope::enter(self);
        if let Some(error) = error() {
            return Err(error);
        }
        let value = work();
        let failure = error();
        // При выходе из внешнего вызова снимаем лимиты до уничтожения результата, поскольку
        // его деструктор может запустить новый анализ.
        drop(scope);
        match failure {
            Some(error) => Err(error),
            None => Ok(value),
        }
    }
}

pub(crate) fn error() -> Option<LimitError> {
    CURRENT.with_borrow(|current| current.as_ref().and_then(|state| state.error))
}

pub(crate) fn remaining_work() -> usize {
    CURRENT.with(|current| {
        current
            .borrow()
            .as_ref()
            .map_or(usize::MAX, |state| state.remaining.max_work)
    })
}

fn spend(work: usize, results: usize) -> bool {
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        let Some(state) = current.as_mut() else {
            return true;
        };
        if state.error.is_some() {
            return false;
        }
        let remaining = &mut state.remaining;
        if work > remaining.max_work {
            state.error = Some(LimitError::WorkLimitExceeded);
            return false;
        }
        if results > remaining.max_results {
            state.error = Some(LimitError::ResultLimitExceeded);
            return false;
        }
        remaining.max_work -= work;
        remaining.max_results -= results;
        true
    })
}

pub(crate) fn charge(work: usize) -> bool {
    spend(work, 0)
}

// Возвращает число результатов, учтенных в пределах оставшегося лимита.
// Если лимита не хватило на все результаты, сохраняет ошибку ResultLimitExceeded.
pub(crate) fn take_results(requested: usize) -> usize {
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        let Some(state) = current.as_mut() else {
            return requested;
        };
        if state.error.is_some() {
            return 0;
        }
        let count = requested.min(state.remaining.max_results);
        state.remaining.max_results -= count;
        if count < requested {
            state.error = Some(LimitError::ResultLimitExceeded);
        }
        count
    })
}

pub(crate) fn result() -> bool {
    spend(0, 1)
}

pub(crate) fn word_too_long(word: &str) -> bool {
    // Если даже байтов не больше лимита, обходить символы UTF-8 не требуется.
    word.len() > MAX_WORD_CHARS && word.chars().nth(MAX_WORD_CHARS).is_some()
}

// Проверяет длину слова в символах и расходует по единице лимита на каждый его байт.
pub(crate) fn word(word: &str) -> bool {
    if word_too_long(word) {
        CURRENT.with(|current| {
            if let Some(state) = current.borrow_mut().as_mut() {
                state.error.get_or_insert(LimitError::WordTooLong);
            }
        });
        return false;
    }
    charge(word.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_spend_preserves_both_budgets_and_error_priority() {
        for (work, results, expected) in [
            (4, 3, LimitError::WorkLimitExceeded),
            (4, 1, LimitError::WorkLimitExceeded),
            (1, 3, LimitError::ResultLimitExceeded),
        ] {
            let limits = Limits {
                max_work: 3,
                max_results: 2,
            };
            let outcome = limits.run(|| {
                assert!(!spend(work, results));
                assert_eq!(remaining_work(), 3);
                CURRENT.with(|current| {
                    assert_eq!(current.borrow().as_ref().unwrap().remaining.max_results, 2);
                });
                assert_eq!(error(), Some(expected));
            });
            assert_eq!(outcome, Err(expected));
        }
    }

    #[test]
    fn rejected_value_is_dropped_after_outer_scope_is_cleared() {
        struct ObserveDrop<'a>(&'a std::cell::Cell<Option<(Option<LimitError>, usize)>>);

        impl Drop for ObserveDrop<'_> {
            fn drop(&mut self) {
                self.0.set(Some((error(), remaining_work())));
            }
        }

        let observed = std::cell::Cell::new(None);
        let outcome = Limits {
            max_work: 0,
            ..Limits::default()
        }
        .run(|| {
            assert!(!charge(1));
            ObserveDrop(&observed)
        });
        assert!(matches!(outcome, Err(LimitError::WorkLimitExceeded)));
        assert_eq!(observed.get(), Some((None, usize::MAX)));
    }

    #[test]
    fn nested_operations_share_limits_and_reject_partial_results() {
        let limit = Limits {
            max_work: 3,
            max_results: 1,
        };
        let outcome = limit.run(|| {
            assert!(charge(2));
            assert!(Limits::default().run(|| charge(1)).unwrap());
            assert!(!charge(1));
            42
        });
        assert_eq!(outcome, Err(LimitError::WorkLimitExceeded));
        assert!(error().is_none());
        assert_eq!(
            limit.run(|| {
                result();
                result();
                42
            }),
            Err(LimitError::ResultLimitExceeded)
        );
    }

    #[test]
    fn limits_are_cleared_on_unwind_and_are_thread_local() {
        let _ = std::panic::catch_unwind(|| Limits::default().run(|| panic!("test")));
        assert!(error().is_none());
        Limits {
            max_work: 0,
            max_results: 0,
        }
        .run(|| {
            std::thread::spawn(|| Limits::default().run(|| assert!(charge(1))).unwrap())
                .join()
                .unwrap();
        })
        .unwrap();
        assert!(Limits::default().run(|| charge(1)).unwrap());
    }

    #[test]
    fn failed_nested_operation_does_not_start_work_and_resets_scope() {
        let limits = Limits {
            max_work: 0,
            ..Limits::default()
        };
        assert_eq!(
            limits.run(|| {
                assert!(!charge(1));
                assert_eq!(
                    Limits::default().run(|| panic!("failed work must not start")),
                    Err(LimitError::WorkLimitExceeded)
                );
            }),
            Err(LimitError::WorkLimitExceeded)
        );
        assert!(error().is_none());
        assert!(Limits::default().run(|| charge(1)).unwrap());
    }

    #[test]
    fn result_batches_spend_the_same_quota_as_individual_rows() {
        for quota in 0..=4 {
            let check = |batch: bool| {
                let mut observed = None;
                let outcome = Limits {
                    max_results: quota,
                    ..Limits::default()
                }
                .run(|| {
                    let count = if batch {
                        take_results(3)
                    } else {
                        (0..3).take_while(|_| result()).count()
                    };
                    observed = Some((count, error(), result(), error()));
                });
                (observed, outcome)
            };
            assert_eq!(check(true), check(false));
        }
        let outcome = Limits {
            max_work: 0,
            ..Limits::default()
        }
        .run(|| {
            assert!(!charge(1));
            assert_eq!(take_results(3), 0);
        });
        assert_eq!(outcome, Err(LimitError::WorkLimitExceeded));
    }
}
