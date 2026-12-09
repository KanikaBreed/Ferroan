// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A private writable copy of a committed SQLite fixture.
use std::path::Path;

pub(crate) struct CopiedStore {
    dir: ferroan_testkit::TempDir,
}

impl CopiedStore {
    pub(crate) fn new(fixture: &str) -> Self {
        let dir = ferroan_testkit::TempDir::new("ferroan-regionstore");
        let store = Self { dir };
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(fixture);
        std::fs::copy(source, store.dir.path().join("store.db")).unwrap();
        store
    }

    pub(crate) fn connection(&self) -> String {
        format!(
            "Data Source={};Version=3",
            self.dir.path().join("store.db").display()
        )
    }
}
