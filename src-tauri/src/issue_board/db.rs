//! Open the ledger. Tests pass their own connection and do not use this.

use std::sync::{Mutex, OnceLock};

use rusqlite::Connection;

use super::store;

pub fn with_db<T>(f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    let db = db()?;
    let guard = db.lock().unwrap_or_else(|err| err.into_inner());
    f(&guard)
}

fn db() -> Result<&'static Mutex<Connection>, String> {
    static DB: OnceLock<Result<Mutex<Connection>, String>> = OnceLock::new();
    match DB.get_or_init(|| {
        let path = crate::paths::app_data_root()
            .join("issue-board")
            .join("issue-board.sqlite");
        store::open(&path).map(Mutex::new)
    }) {
        Ok(mutex) => Ok(mutex),
        Err(err) => Err(err.clone()),
    }
}
