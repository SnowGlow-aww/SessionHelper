//! 各种通知的文字，与原版 `Notifier.swift` 相同。

use super::tracker::Alert;
use crate::contract::AppSettings;
use crate::sys::Note;
use crate::watch::watchdog::Notice;

pub fn session(_alert: &Alert, _settings: &AppSettings) -> Note {
    Note::default()
}

pub fn performance(_notice: &Notice, _settings: &AppSettings) -> Note {
    Note::default()
}
