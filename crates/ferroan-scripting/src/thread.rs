// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The script thread.
//!
//! D6 gives the SLua engine its own thread, the same shape as the region frame
//! thread: a named `std::thread` that starts, parks until it is told to stop,
//! and is joined by its owner. This thread does not link Linden's engine and
//! does not run a script. The C interface over `Executor` is a later row.

use std::error::Error;
use std::fmt;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

/// The name set on the script thread.
pub const THREAD_NAME: &str = "ferroan-script";

/// The script thread did not start, or it did not finish.
#[derive(Debug)]
pub enum ThreadError {
    /// `std::thread::Builder::spawn` failed.
    Spawn,
    /// The thread ended before it reported that it had started.
    Ready,
    /// The thread panicked. The panic stays on that thread.
    Join,
}

impl fmt::Display for ThreadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Spawn => "script thread did not start",
            Self::Ready => "script thread ended before it started",
            Self::Join => "script thread panicked",
        })
    }
}

impl Error for ThreadError {}

/// One script thread.
///
/// [`Self::start`] returns after the thread is parked. [`Self::stop`] joins it.
/// Drop joins it too. There is one thread, and it is the only thread this
/// value starts.
pub struct ScriptThread {
    name: String,
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl ScriptThread {
    /// Start the script thread and wait until it is parked.
    pub fn start() -> Result<Self, ThreadError> {
        let (stop_tx, stop_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let name = std::thread::current()
                    .name()
                    .unwrap_or(THREAD_NAME)
                    .to_owned();
                let _ = ready_tx.send(name);
                let _ = stop_rx.recv();
            })
            .map_err(|_| ThreadError::Spawn)?;
        let name = match ready_rx.recv() {
            Ok(name) => name,
            Err(_) => {
                let _ = thread.join();
                return Err(ThreadError::Ready);
            }
        };
        Ok(Self {
            name,
            stop: Some(stop_tx),
            thread: Some(thread),
        })
    }

    /// The name the running thread reported.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The thread has been joined, or it has already finished.
    pub fn finished(&self) -> bool {
        match &self.thread {
            None => true,
            Some(thread) => thread.is_finished(),
        }
    }

    /// Unblock the thread and join it. A second call does nothing.
    pub fn stop(&mut self) -> Result<(), ThreadError> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| ThreadError::Join)?;
        }
        Ok(())
    }
}

impl Drop for ScriptThread {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
