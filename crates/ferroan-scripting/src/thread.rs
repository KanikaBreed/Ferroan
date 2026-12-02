// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The script thread.
//!
//! D6 gives the SLua engine its own thread, the same shape as the region frame
//! thread: a named `std::thread` that starts, parks until it is told to stop,
//! and is joined by its owner. That thread opens [`crate::Executor`] and runs
//! its one chunk. Park and wake are a later row.

use std::error::Error;
use std::fmt;
use std::sync::mpsc::{self, Sender};
use std::thread::{JoinHandle, ThreadId};

use ferroan_diag::{Kind, SCRIPT_CHUNK_BYTES, refuse};

use crate::executor::{CHUNK_BYTES, ExecError, Executor};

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

enum Job {
    Eval {
        chunk: Vec<u8>,
        reply: Sender<Result<(i32, ThreadId), ExecError>>,
    },
    Stop,
}

/// One script thread.
///
/// [`Self::start`] returns after the thread is parked. [`Self::eval`] runs the
/// one chunk on that thread. [`Self::stop`] joins it. Drop joins it too.
/// There is one thread, and it is the only thread this value starts.
pub struct ScriptThread {
    name: String,
    id: ThreadId,
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl ScriptThread {
    /// Start the script thread and wait until it is parked.
    pub fn start() -> Result<Self, ThreadError> {
        let (job_tx, job_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let name = std::thread::current()
                    .name()
                    .unwrap_or(THREAD_NAME)
                    .to_owned();
                let _ = ready_tx.send(name);
                let mut vm = None;
                while let Ok(job) = job_rx.recv() {
                    match job {
                        Job::Stop => break,
                        Job::Eval { chunk, reply } => {
                            let id = std::thread::current().id();
                            let _ =
                                reply.send(eval_chunk(&mut vm, &chunk).map(|value| (value, id)));
                        }
                    }
                }
            })
            .map_err(|_| ThreadError::Spawn)?;
        let name = match ready_rx.recv() {
            Ok(name) => name,
            Err(_) => {
                let _ = thread.join();
                return Err(ThreadError::Ready);
            }
        };
        let id = thread.thread().id();
        Ok(Self {
            name,
            id,
            jobs: Some(job_tx),
            thread: Some(thread),
        })
    }

    /// The id of the script thread.
    pub fn id(&self) -> ThreadId {
        self.id
    }

    /// Run one chunk on the script thread and return its integer.
    ///
    /// The length is checked before the chunk is copied onto that thread.
    /// A second call uses the same environment and is refused.
    pub fn eval(&self, chunk: &[u8]) -> Result<i32, ExecError> {
        self.drive(chunk).map(|(value, _)| value)
    }

    /// Run one chunk and report the thread that executed it.
    pub fn eval_thread(&self, chunk: &[u8]) -> Result<(i32, ThreadId), ExecError> {
        self.drive(chunk)
    }

    fn drive(&self, chunk: &[u8]) -> Result<(i32, ThreadId), ExecError> {
        let len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ExecError::Chunk);
        }
        let Some(jobs) = &self.jobs else {
            return Err(ExecError::Open);
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        jobs.send(Job::Eval {
            chunk: chunk.to_vec(),
            reply: reply_tx,
        })
        .map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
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
        if let Some(jobs) = self.jobs.take() {
            let _ = jobs.send(Job::Stop);
        }
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| ThreadError::Join)?;
        }
        Ok(())
    }
}

fn eval_chunk(vm: &mut Option<Executor>, chunk: &[u8]) -> Result<i32, ExecError> {
    if vm.is_none() {
        *vm = Some(Executor::open()?);
    }
    match vm.as_mut() {
        Some(opened) => opened.eval(chunk),
        None => Err(ExecError::Open),
    }
}

impl Drop for ScriptThread {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
