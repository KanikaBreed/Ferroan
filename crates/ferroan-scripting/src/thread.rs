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

use crate::stats::{ScriptAccount, ScriptWire};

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
    account: ScriptAccount,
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
            account: ScriptAccount::new(),
        })
    }

    /// The number of running scripts the harness reports.
    pub fn set_running(&mut self, count: i32) {
        self.account.set_running(count);
    }

    /// Record one frame's script ticks. They are converted once, and one event is counted.
    pub fn add_execution(&mut self, ticks: i64, frequency: i64) {
        self.account.add_execution(ticks, frequency);
    }

    /// Store the frame's sim FPS and time dilation.
    pub fn set_region_clock(&mut self, sim_fps: f32, time_dilation: f32) {
        self.account.set_region_clock(sim_fps, time_dilation);
    }

    /// `llGetRegionFPS`.
    pub fn region_fps(&self) -> f32 {
        self.account.region_fps()
    }

    /// `llGetRegionTimeDilation`.
    pub fn region_time_dilation(&self) -> f32 {
        self.account.region_time_dilation()
    }

    /// The three script stats. Script time and the event count reset.
    pub fn report(&mut self, per_frame_factor: f32, update_time_factor: f32) -> ScriptWire {
        self.account.report(per_frame_factor, update_time_factor)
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
