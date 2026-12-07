//! Las entradas del registro de eventos (especificación, d): hora UTC del emisor, nivel y texto.

use jiff::Timestamp;
use serde::Serialize;

/// La gravedad de una entrada; en el JSON, `info`, `warning` o `error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogEntry {
    pub at: Timestamp,
    pub level: Level,
    pub text: String,
}

impl LogEntry {
    pub fn info(at: Timestamp, text: impl Into<String>) -> LogEntry {
        LogEntry {
            at,
            level: Level::Info,
            text: text.into(),
        }
    }

    pub fn warning(at: Timestamp, text: impl Into<String>) -> LogEntry {
        LogEntry {
            at,
            level: Level::Warning,
            text: text.into(),
        }
    }

    pub fn error(at: Timestamp, text: impl Into<String>) -> LogEntry {
        LogEntry {
            at,
            level: Level::Error,
            text: text.into(),
        }
    }
}
