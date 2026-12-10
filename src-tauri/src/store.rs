//! A JSON document kept in memory and written to disk in the background.
//!
//! Same idea as `persistentJsonStore.ts`: mutations only flip a dirty flag, and a saver thread
//! coalesces bursts of changes into one atomic write (temp file + rename). The hot path never
//! touches the disk.

use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

pub struct JsonStore<T> {
    path: PathBuf,
    data: Mutex<T>,
    dirty: AtomicBool,
}

impl<T: Serialize> JsonStore<T> {
    /// Loads the file, or starts from `fallback` when it is missing or unreadable.
    pub fn open(path: PathBuf, parse: impl FnOnce(&str) -> Option<T>, fallback: impl FnOnce() -> T) -> Arc<Self> {
        let data = fs::read_to_string(&path).ok().and_then(|text| parse(&text)).unwrap_or_else(fallback);
        Arc::new(Self { path, data: Mutex::new(data), dirty: AtomicBool::new(false) })
    }

    pub fn read(&self) -> MutexGuard<'_, T> {
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs a mutation and schedules a save.
    pub fn update<R>(&self, mutate: impl FnOnce(&mut T) -> R) -> R {
        let result = mutate(&mut self.read());
        self.dirty.store(true, Ordering::Release);
        result
    }

    /// Writes now if anything changed. Called by the saver thread and on exit.
    pub fn flush(&self) -> io::Result<()> {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&*self.read()).map_err(io::Error::other)?;
        write_atomically(&self.path, &bytes)
    }
}

impl<T: Serialize + Send + 'static> JsonStore<T> {
    pub fn spawn_saver(self: &Arc<Self>) {
        let store = Arc::clone(self);
        thread::Builder::new()
            .name("clippo-saver".to_owned())
            .spawn(move || loop {
                thread::sleep(SAVE_DEBOUNCE);
                if let Err(error) = store.flush() {
                    eprintln!("[Clippo] Could not save {}: {error}", store.path.display());
                }
            })
            .expect("spawning the saver thread");
    }
}

fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_when_dirty_and_reloads() {
        let dir = std::env::temp_dir().join(format!("clippo-store-{}", std::process::id()));
        let path = dir.join("doc.json");
        let store = JsonStore::open(path.clone(), |text| serde_json::from_str(text).ok(), Vec::<u32>::new);
        store.flush().unwrap();
        assert!(!path.exists());

        store.update(|values| values.push(4));
        store.flush().unwrap();
        let reopened = JsonStore::open(path, |text| serde_json::from_str(text).ok(), Vec::<u32>::new);
        assert_eq!(*reopened.read(), vec![4]);
        fs::remove_dir_all(dir).unwrap();
    }
}
