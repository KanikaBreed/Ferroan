// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Dev-only test helpers shared by every crate in the workspace.
//!
//! [`TempDir`] creates a unique folder under the system temp directory and
//! removes it, with everything inside, when the guard is dropped, including
//! when the test panics. Tests that need scratch space hold a guard for the
//! whole test so `cargo test` leaves nothing behind in the temp folder.
//!
//! Create the guard first in a test: locals drop in reverse declaration
//! order, so a guard declared before a store, pool or file handle closes
//! those first and then removes the folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Distinguishes guards created in the same nanosecond by one process.
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A unique folder under the system temp directory, removed when dropped.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates `<temp_dir>/<prefix>-<pid>-<nanos>-<sequence>` and returns a
    /// guard that removes the folder, with its contents, on drop.
    ///
    /// Panics when the folder cannot be created: a test without writable
    /// scratch space cannot run, and the panic names the path.
    pub fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default();
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}-{sequence}",
            std::process::id(),
            nanos
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => Self { path },
            Err(error) => panic!(
                "could not create the test folder {}: {error}",
                path.display()
            ),
        }
    }

    /// The folder the guard owns. It exists for the whole lifetime of the
    /// guard and is removed with its contents afterwards.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Removal runs while a panicking test unwinds, so a failed assertion
        // still leaves nothing behind. A transient Windows sharing violation
        // must not fail an assertion that already passed, so retry briefly
        // and then warn instead of panicking inside a drop.
        for attempt in 0..3 {
            match std::fs::remove_dir_all(&self.path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    if attempt == 2 {
                        eprintln!(
                            "the test folder {} was not removed: {error}",
                            self.path.display()
                        );
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guard_creates_its_folder_and_removes_it_on_drop() {
        let path;
        {
            let dir = TempDir::new("ferroan-testkit-self");
            path = dir.path().to_path_buf();
            assert!(path.is_dir());
            std::fs::write(path.join("inside.txt"), b"x").unwrap();
            assert!(path.join("inside.txt").exists());
        }
        assert!(!path.exists(), "the guard left {} behind", path.display());
    }

    #[test]
    fn a_guard_removes_its_folder_when_the_test_panics() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            // The guard lives inside the closure: the panic unwinds through
            // it, so its drop removes the folder during the unwind itself,
            // before catch_unwind returns.
            let dir = TempDir::new("ferroan-testkit-panic");
            sender.send(dir.path().to_path_buf()).unwrap();
            std::fs::write(dir.path().join("file"), b"x").unwrap();
            panic!("intentional");
        }));
        assert!(result.is_err());
        let path = receiver.recv().unwrap();
        assert!(!path.exists(), "the unwind left {} behind", path.display());
    }

    #[test]
    fn guards_in_one_process_get_distinct_folders() {
        let first = TempDir::new("ferroan-testkit-uniq");
        let second = TempDir::new("ferroan-testkit-uniq");
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir());
        assert!(second.path().is_dir());
    }

    #[test]
    fn dropping_a_guard_whose_folder_is_gone_is_quiet() {
        let dir = TempDir::new("ferroan-testkit-gone");
        std::fs::remove_dir_all(dir.path()).unwrap();
        drop(dir); // must not panic
    }
}
