#![doc = include_str!("../README.md")]
//!
//! # Справочник API
//!
//! - [`analyzer()`] создает экземпляр [`MorphAnalyzer`] со встроенными словарями.
//! - [`WordForms`] содержит таблицы склонения слова, а [`FioForms`] - таблицу склонения ФИО.
//! - [`Parse`] хранит один разбор слова. По нему можно узнать грамматические признаки
//!   ([`Grammeme`]) и подобрать форму с нужными признаками.
//! - Через [`FioInput`] можно задать пол и роли частей ФИО. [`FioParse`] хранит результат
//!   распознавания и позволяет получить формы ФИО по падежам.
//! - [`Error`] описывает ошибки ввода и загрузки словарей, а также превышение лимитов анализа.
#![warn(missing_docs)]

mod analyzer;
mod api;
mod data;
mod dawg;
mod dict;
mod fio;
mod limits;
mod rules;

pub use analyzer::Error as InitializationError;
pub use api::{
    Cases, Error, FioForms, FioInput, FioParse, MorphAnalyzer, SuggestOptions, WordForms,
    WordVariant, analyzer,
};
pub use fio::{FioForm, Gender, Notice, NoticeKind, Part, PartKind};
pub use limits::LimitError;

pub use analyzer::grammar::{Case, Category, Grammeme, GrammemeSet};
pub use analyzer::parse::{Method, Parse};
pub use analyzer::tag::Tag;

pub(crate) use analyzer::Analyzer;
