// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The script thread.
//!
//! D6 gives the SLua engine its own thread, the same shape as the region frame
//! thread: a named `std::thread` that starts, parks until it is told to stop,
//! and is joined by its owner. That thread opens [`crate::Executor`] and runs
//! its one chunk and the default script. Park and wake are a later row.

use std::error::Error;
use std::fmt;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::thread::{JoinHandle, ThreadId};

use ferroan_diag::{Kind, SCRIPT_CHUNK_BYTES, SCRIPT_THREAD_MAILBOX, refuse};

use crate::executor::{CHUNK_BYTES, ExecError, Executor, HostSay, run_script};

/// The name set on the script thread.
pub const THREAD_NAME: &str = "ferroan-script";

/// Commands the script thread holds at once.
const MAILBOX: usize = 1;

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
        body: Receiver<Vec<u8>>,
        reply: Sender<Result<(i32, ThreadId), ExecError>>,
    },
    #[cfg(test)]
    Hold {
        entered: Sender<()>,
        release: Receiver<()>,
    },
    Script {
        source: Vec<u8>,
        lsl: bool,
        reply: Sender<Result<(HostSay, ThreadId), ExecError>>,
    },
    Stop,
}

/// One script thread.
///
/// [`Self::start`] returns after the thread is parked. [`Self::eval`] runs the
/// one chunk on that thread. [`Self::run_script`] runs the default script
/// there too. [`Self::stop`] joins it. Drop joins it too. There is one thread,
/// and it is the only thread this value starts.
pub struct ScriptThread {
    name: String,
    id: ThreadId,
    jobs: Option<SyncSender<Job>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl ScriptThread {
    /// Start the script thread and wait until it is parked.
    pub fn start() -> Result<Self, ThreadError> {
        let (job_tx, job_rx) = mpsc::sync_channel(MAILBOX);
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
                        Job::Eval { body, reply } => {
                            let id = std::thread::current().id();
                            let outcome = match body.recv() {
                                Ok(chunk) => eval_chunk(&mut vm, &chunk).map(|value| (value, id)),
                                Err(_) => Err(ExecError::Open),
                            };
                            let _ = reply.send(outcome);
                        }
                        #[cfg(test)]
                        Job::Hold { entered, release } => {
                            let _ = entered.send(());
                            let _ = release.recv();
                        }
                        Job::Script { source, lsl, reply } => {
                            let id = std::thread::current().id();
                            let _ = reply.send(run_script(&source, lsl).map(|say| (say, id)));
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
            thread: Mutex::new(Some(thread)),
        })
    }

    /// The id of the script thread.
    pub fn id(&self) -> ThreadId {
        self.id
    }

    /// Run one chunk on the script thread and return its integer.
    ///
    /// The length is checked, then the mailbox reserves its one slot, and only
    /// then is the chunk copied. A full mailbox is refused. A second call uses
    /// the same environment and is refused by the engine.
    pub fn eval(&self, chunk: &[u8]) -> Result<i32, ExecError> {
        self.drive(chunk).map(|(value, _)| value)
    }

    /// Run one chunk and report the thread that executed it.
    pub fn eval_thread(&self, chunk: &[u8]) -> Result<(i32, ThreadId), ExecError> {
        self.drive(chunk)
    }

    /// Run one default script on this thread and report the thread that said.
    ///
    /// The length is checked before the source is copied onto that thread.
    /// The host callback runs on the same thread as the native call.
    pub fn run_script(&self, source: &[u8], lsl: bool) -> Result<(HostSay, ThreadId), ExecError> {
        let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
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
        jobs.send(Job::Script {
            source: source.to_vec(),
            lsl,
            reply: reply_tx,
        })
        .map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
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
        let (body_tx, body_rx) = mpsc::sync_channel(1);
        let (reply_tx, reply_rx) = mpsc::channel();
        match jobs.try_send(Job::Eval {
            body: body_rx,
            reply: reply_tx,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                refuse(SCRIPT_THREAD_MAILBOX, Kind::Hard, 1, 2, "script.thread");
                return Err(ExecError::Mailbox);
            }
            Err(TrySendError::Disconnected(_)) => return Err(ExecError::Open),
        }
        body_tx.send(chunk.to_vec()).map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
    }

    /// Hold the worker inside one command so another caller can fill the mailbox.
    #[cfg(test)]
    fn park_until(&self, entered: Sender<()>, release: Receiver<()>) -> Result<(), ExecError> {
        let Some(jobs) = &self.jobs else {
            return Err(ExecError::Open);
        };
        match jobs.try_send(Job::Hold { entered, release }) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(ExecError::Mailbox),
            Err(TrySendError::Disconnected(_)) => Err(ExecError::Open),
        }
    }

    /// The name the running thread reported.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The thread has been joined, or it has already finished.
    pub fn finished(&self) -> bool {
        let guard = match self.thread.lock() {
            Ok(guard) => guard,
            Err(poison) => poison.into_inner(),
        };
        match &*guard {
            None => true,
            Some(thread) => thread.is_finished(),
        }
    }

    /// Unblock the thread and join it. A second call does nothing.
    ///
    /// This still waits for the one mailbox slot. Callers that only evaluate
    /// do not.
    pub fn stop(&mut self) -> Result<(), ThreadError> {
        if let Some(jobs) = self.jobs.take() {
            let _ = jobs.send(Job::Stop);
        }
        let handle = match self.thread.get_mut() {
            Ok(slot) => slot.take(),
            Err(poison) => poison.into_inner().take(),
        };
        if let Some(thread) = handle {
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::Duration;

    use super::{CHUNK_BYTES, ExecError, ScriptThread};

    #[test]
    fn a_full_mailbox_refuses_before_the_copy() {
        let worker = Arc::new(ScriptThread::start().unwrap());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        worker.park_until(entered_tx, release_rx).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let (done_tx, done_rx) = mpsc::channel();
        let mut joins = Vec::new();
        for _ in 0..4 {
            let worker = Arc::clone(&worker);
            let done_tx = done_tx.clone();
            joins.push(thread::spawn(move || {
                let result = worker.eval(b"return 1");
                let _ = done_tx.send(matches!(result, Err(ExecError::Mailbox)));
            }));
        }
        drop(done_tx);

        let mut refused = 0;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while refused < 3 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            match done_rx.recv_timeout(left) {
                Ok(true) => refused += 1,
                Ok(false) => panic!("a caller finished while the worker was parked"),
                Err(_) => break,
            }
        }
        assert_eq!(refused, 3);
        assert!(done_rx.recv_timeout(Duration::from_millis(50)).is_err());

        let huge = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        assert!(matches!(worker.eval(&huge), Err(ExecError::Chunk)));

        drop(release_tx);
        assert!(!done_rx.recv_timeout(Duration::from_secs(5)).unwrap());
        for join in joins {
            join.join().unwrap();
        }
    }

    #[test]
    fn a_second_chunk_is_still_the_engine_refusal() {
        let worker = ScriptThread::start().unwrap();
        assert_eq!(worker.eval(b"return 40 + 2").unwrap(), 42);
        match worker.eval(b"return 1") {
            Err(ExecError::Engine(message)) => {
                assert!(
                    message.contains("already ran"),
                    "unexpected engine text {message}"
                );
            }
            other => panic!("expected the engine refusal, got {other:?}"),
        }
    }
}
