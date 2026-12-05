//! История вычислений: файл `~/.local/state/syn-calc/history.toml`
//! (список «выражение = результат», не больше [`MAX`] записей).

use serde::{Deserialize, Serialize};

/// Запись истории.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Выражение как введено.
    pub expr: String,
    /// Результат (текст дисплея на момент «=»).
    pub result: String,
    /// Результат числом — подстановка в новое выражение.
    pub value: f64,
}

/// Максимум записей в файле.
pub const MAX: usize = 200;

fn file() -> Option<std::path::PathBuf> {
    Some(synshell_common::paths::state_home().join("syn-calc").join("history.toml"))
}

/// Прочитать историю (пусто — если файла нет или он битый).
pub fn load() -> Vec<Entry> {
    let Some(f) = file() else {
        return Vec::new();
    };
    let Ok(s) = std::fs::read_to_string(&f) else {
        return Vec::new();
    };
    toml::from_str::<Vec<Entry>>(&s).unwrap_or_default()
}

/// Сохранить историю (хвост [`MAX`]); ошибки только в журнал.
pub fn save(entries: &[Entry]) {
    let Some(f) = file() else {
        return;
    };
    let tail = &entries[entries.len().saturating_sub(MAX)..];
    if let Err(e) = std::fs::create_dir_all(f.parent().unwrap()) {
        tracing::warn!("история: каталог не создан: {e}");
        return;
    }
    match toml::to_string_pretty(tail) {
        Ok(s) => {
            if let Err(e) = std::fs::write(&f, s) {
                tracing::warn!("история: файл не записан: {e}");
            }
        }
        Err(e) => tracing::warn!("история: сериализация: {e}"),
    }
}