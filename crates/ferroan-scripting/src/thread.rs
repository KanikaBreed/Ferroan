// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The script thread.
//!
//! D6 gives the SLua engine its own thread, the same shape as the region frame
//! thread: a named `std::thread` that starts, parks until it is told to stop,
//! and is joined by its owner. That thread opens [`crate::Executor`] and runs
//! its one chunk and the default script. The memory account runs on this
//! thread. Park and wake are a later row.
//! An eval or a memory call is refused once [`MAILBOX`] already holds one. A default-script
//! command is refused once [`COMMAND_QUEUE`] requests are already waiting.
//! Each source is copied only after its own queue accepts it.

use std::error::Error;
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, ThreadId};

use ferroan_diag::{Kind, SCRIPT_CHUNK_BYTES, SCRIPT_COMMAND_QUEUE, SCRIPT_THREAD_MAILBOX, refuse};

use crate::executor::{
    CHUNK_BYTES, ExecError, Executor, HostSay, MemoryFault, MemoryGrow, MemoryHost, MemoryPair,
    memory_fault, memory_grow, memory_host, memory_pair, run_script,
};

/// The name set on the script thread.
pub const THREAD_NAME: &str = "ferroan-script";

/// Evals the script thread holds at once. The worker may be inside another
/// command; this is only the waiting slot.
const MAILBOX: usize = 1;

/// Default-script commands that may wait on the script thread. The worker
/// holds the command it is running, so this many more can sit in the channel.
pub const COMMAND_QUEUE: usize = 64;

/// The channel holds one reserved eval and the reserved script commands.
const JOB_SLOTS: usize = MAILBOX + COMMAND_QUEUE;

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
    Script {
        source: Receiver<Vec<u8>>,
        lsl: bool,
        reply: Sender<Result<(HostSay, ThreadId), ExecError>>,
        /// Runs on this worker after the native say, before the reply.
        deliver: Box<dyn FnOnce(&HostSay) + Send>,
    },
    Grow {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryGrow, ExecError>>,
    },
    Host {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryHost, ExecError>>,
    },
    Pair {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryPair, ExecError>>,
    },
    Fault {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryFault, ExecError>>,
    },
    #[cfg(test)]
    Hold {
        entered: Sender<()>,
        release: Receiver<()>,
    },
    /// A queued command that does not run the engine. The queue test fills
    /// [`COMMAND_QUEUE`] with these.
    #[cfg(test)]
    Pending {
        done: Sender<()>,
    },
    Stop,
}

struct Ready {
    name: String,
    ran: Arc<Mutex<ThreadId>>,
}

struct Waiting {
    mailbox: usize,
    command: usize,
}

/// One script thread.
///
/// [`Self::start`] returns after the thread is parked. [`Self::eval`] runs the
/// one chunk on that thread. [`Self::run_script`] runs the default script
/// there too. The memory calls run on that thread. [`Self::stop`] joins it. Drop joins it too. There is one thread,
/// and it is the only thread this value starts.
pub struct ScriptThread {
    name: String,
    id: ThreadId,
    jobs: Option<SyncSender<Job>>,
    waiting: Arc<Mutex<Waiting>>,
    ran: Arc<Mutex<ThreadId>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl ScriptThread {
    /// Start the script thread and wait until it is parked.
    pub fn start() -> Result<Self, ThreadError> {
        let (job_tx, job_rx) = mpsc::sync_channel(JOB_SLOTS);
        let (ready_tx, ready_rx) = mpsc::channel();
        let waiting = Arc::new(Mutex::new(Waiting {
            mailbox: 0,
            command: 0,
        }));
        let worker_waiting = Arc::clone(&waiting);
        let thread = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let name = std::thread::current()
                    .name()
                    .unwrap_or(THREAD_NAME)
                    .to_owned();
                let ran = Arc::new(Mutex::new(std::thread::current().id()));
                let _ = ready_tx.send(Ready {
                    name,
                    ran: Arc::clone(&ran),
                });
                let mut vm = None;
                while let Ok(job) = job_rx.recv() {
                    match job {
                        Job::Stop => break,
                        Job::Eval { body, reply } => {
                            release_slot(&worker_waiting, true);
                            let id = std::thread::current().id();
                            let outcome = match body.recv() {
                                Ok(chunk) => eval_chunk(&mut vm, &chunk).map(|value| (value, id)),
                                Err(_) => Err(ExecError::Open),
                            };
                            let _ = reply.send(outcome);
                        }
                        Job::Script {
                            source,
                            lsl,
                            reply,
                            deliver,
                        } => {
                            release_slot(&worker_waiting, false);
                            let id = std::thread::current().id();
                            let outcome = match source.recv() {
                                Ok(owned) => match run_script(&owned, lsl) {
                                    Ok(say) => {
                                        deliver(&say);
                                        Ok((say, id))
                                    }
                                    Err(error) => Err(error),
                                },
                                Err(_) => Err(ExecError::Open),
                            };
                            let _ = reply.send(outcome);
                        }
                        Job::Grow { source, reply } => {
                            release_slot(&worker_waiting, true);
                            let value = match source.recv() {
                                Ok(source) => memory_grow(&source),
                                Err(_) => Err(ExecError::Open),
                            };
                            note(&ran);
                            let _ = reply.send(value);
                        }
                        Job::Host { source, reply } => {
                            release_slot(&worker_waiting, true);
                            let value = match source.recv() {
                                Ok(source) => memory_host(&source),
                                Err(_) => Err(ExecError::Open),
                            };
                            note(&ran);
                            let _ = reply.send(value);
                        }
                        Job::Pair { source, reply } => {
                            release_slot(&worker_waiting, true);
                            let value = match source.recv() {
                                Ok(source) => memory_pair(&source),
                                Err(_) => Err(ExecError::Open),
                            };
                            note(&ran);
                            let _ = reply.send(value);
                        }
                        Job::Fault { source, reply } => {
                            release_slot(&worker_waiting, true);
                            let value = match source.recv() {
                                Ok(source) => memory_fault(&source),
                                Err(_) => Err(ExecError::Open),
                            };
                            note(&ran);
                            let _ = reply.send(value);
                        }
                        #[cfg(test)]
                        Job::Hold { entered, release } => {
                            release_slot(&worker_waiting, true);
                            let _ = entered.send(());
                            let _ = release.recv();
                        }
                        #[cfg(test)]
                        Job::Pending { done } => {
                            release_slot(&worker_waiting, false);
                            let _ = done.send(());
                        }
                    }
                }
            })
            .map_err(|_| ThreadError::Spawn)?;
        let ready = match ready_rx.recv() {
            Ok(ready) => ready,
            Err(_) => {
                let _ = thread.join();
                return Err(ThreadError::Ready);
            }
        };
        let id = thread.thread().id();
        Ok(Self {
            name: ready.name,
            id,
            jobs: Some(job_tx),
            waiting,
            ran: ready.ran,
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
    /// The copy waits until the command queue accepts the request.
    /// The host callback runs on the same thread as the native call.
    /// [`Self::run_script_with`] is that callback. This call delivers nothing.
    pub fn run_script(&self, source: &[u8], lsl: bool) -> Result<(HostSay, ThreadId), ExecError> {
        self.run_script_with(source, lsl, |_say| {})
    }

    /// Run one default script and invoke `deliver` on this thread before returning.
    ///
    /// `deliver` sees the say the native call recorded. One script keeps one
    /// delivery in flight: the worker does not start another script until
    /// `deliver` returns. The source is copied only after the command queue
    /// accepts the request.
    pub fn run_script_with<F>(
        &self,
        source: &[u8],
        lsl: bool,
        deliver: F,
    ) -> Result<(HostSay, ThreadId), ExecError>
    where
        F: FnOnce(&HostSay) + Send + 'static,
    {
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
        let (reply_tx, reply_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.enqueue(
            Job::Script {
                source: body_rx,
                lsl,
                reply: reply_tx,
                deliver: Box::new(deliver),
            },
            false,
        )?;
        body_tx.send(source.to_vec()).map_err(|_| ExecError::Open)?;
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
        let (body_tx, body_rx) = mpsc::sync_channel(1);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.enqueue(
            Job::Eval {
                body: body_rx,
                reply: reply_tx,
            },
            true,
        )?;
        body_tx
            .send(owned_source(chunk))
            .map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
    }

    /// Reserve one slot, then send. The caller copies the source only after
    /// this returns `Ok`. `mailbox` selects the one-deep eval slot; otherwise
    /// the reservation is a default-script command.
    fn enqueue(&self, job: Job, mailbox: bool) -> Result<(), ExecError> {
        {
            let mut waiting = match self.waiting.lock() {
                Ok(guard) => guard,
                Err(poison) => poison.into_inner(),
            };
            if mailbox {
                if waiting.mailbox >= MAILBOX {
                    refuse(SCRIPT_THREAD_MAILBOX, Kind::Hard, 1, 2, "script.thread");
                    return Err(ExecError::Mailbox);
                }
                waiting.mailbox += 1;
            } else if waiting.command >= COMMAND_QUEUE {
                let cap = u64::try_from(COMMAND_QUEUE).unwrap_or(u64::MAX);
                refuse(
                    SCRIPT_COMMAND_QUEUE,
                    Kind::Hard,
                    cap,
                    cap.saturating_add(1),
                    "script.command",
                );
                return Err(ExecError::Backlog);
            } else {
                waiting.command += 1;
            }
        }
        let Some(jobs) = &self.jobs else {
            release_slot(&self.waiting, mailbox);
            return Err(ExecError::Open);
        };
        match jobs.try_send(job) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                release_slot(&self.waiting, mailbox);
                if mailbox {
                    refuse(SCRIPT_THREAD_MAILBOX, Kind::Hard, 1, 2, "script.thread");
                    Err(ExecError::Mailbox)
                } else {
                    let cap = u64::try_from(COMMAND_QUEUE).unwrap_or(u64::MAX);
                    refuse(
                        SCRIPT_COMMAND_QUEUE,
                        Kind::Hard,
                        cap,
                        cap.saturating_add(1),
                        "script.command",
                    );
                    Err(ExecError::Backlog)
                }
            }
            Err(TrySendError::Disconnected(_)) => {
                release_slot(&self.waiting, mailbox);
                Err(ExecError::Open)
            }
        }
    }

    /// Hold the worker inside one command so another caller can fill the mailbox.
    #[cfg(test)]
    fn park_until(&self, entered: Sender<()>, release: Receiver<()>) -> Result<(), ExecError> {
        self.enqueue(Job::Hold { entered, release }, true)
    }

    /// Park the worker and return the sender that releases it.
    #[cfg(test)]
    fn hold(&self) -> Result<Sender<()>, ExecError> {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        self.park_until(entered_tx, release_rx)?;
        entered_rx.recv().map_err(|_| ExecError::Open)?;
        Ok(release_tx)
    }

    /// The name the running thread reported.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The thread that ran the last memory call.
    pub fn ran_on(&self) -> ThreadId {
        match self.ran.lock() {
            Ok(id) => *id,
            Err(poison) => *poison.into_inner(),
        }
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

    /// Run the resize source on this thread.
    pub fn memory_grow(&self, source: &[u8]) -> Result<MemoryGrow, ExecError> {
        self.submit_source(source, |source, reply| Job::Grow { source, reply })
    }

    /// Run the host-function source on this thread.
    pub fn memory_host(&self, source: &[u8]) -> Result<MemoryHost, ExecError> {
        self.submit_source(source, |source, reply| Job::Host { source, reply })
    }

    /// Run the two-script source on this thread.
    pub fn memory_pair(&self, source: &[u8]) -> Result<MemoryPair, ExecError> {
        self.submit_source(source, |source, reply| Job::Pair { source, reply })
    }

    /// Run an uncaught allocation on this thread.
    pub fn memory_fault(&self, source: &[u8]) -> Result<MemoryFault, ExecError> {
        self.submit_source(source, |source, reply| Job::Fault { source, reply })
    }

    /// Take the mailbox slot, then copy. An overlong source is refused first
    /// and does not take the slot. A full mailbox is refused before the copy.
    fn submit_source<T>(
        &self,
        source: &[u8],
        build: impl FnOnce(Receiver<Vec<u8>>, Sender<Result<T, ExecError>>) -> Job,
    ) -> Result<T, ExecError> {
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
        let (body_tx, body_rx) = mpsc::sync_channel(1);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.enqueue(build(body_rx, reply_tx), true)?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ExecError::Open)?;
        wait_reply(reply_rx)
    }

    /// Unblock the thread and join it. A second call does nothing.
    ///
    /// This waits until the channel accepts `Stop`. A full mailbox and a full
    /// command queue both occupy that channel.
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

fn release_slot(waiting: &Mutex<Waiting>, mailbox: bool) {
    let mut waiting = match waiting.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    };
    if mailbox {
        waiting.mailbox = waiting.mailbox.saturating_sub(1);
    } else {
        waiting.command = waiting.command.saturating_sub(1);
    }
}

fn stopped() -> ExecError {
    ExecError::Engine("script thread stopped".to_owned())
}

fn wait_reply<T>(reply: Receiver<Result<T, ExecError>>) -> Result<T, ExecError> {
    match reply.recv() {
        Ok(value) => value,
        Err(_) => Err(stopped()),
    }
}

fn note(ran: &Mutex<ThreadId>) {
    let id = std::thread::current().id();
    match ran.lock() {
        Ok(mut slot) => *slot = id,
        Err(poison) => *poison.into_inner() = id,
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

/// Copy `source` onto the script thread. Callers invoke this only after the
/// mailbox has accepted the request.
fn owned_source(source: &[u8]) -> Vec<u8> {
    #[cfg(test)]
    {
        COUNT_SOURCE.with(|flag| {
            if flag.get() {
                let _ = SOURCE_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }
    source.to_vec()
}

#[cfg(test)]
thread_local! {
    static COUNT_SOURCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
static SOURCE_COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::Duration;

    use super::{CHUNK_BYTES, COMMAND_QUEUE, ExecError, Job, ScriptThread};

    #[test]
    fn a_full_mailbox_refuses_before_the_copy() {
        super::SOURCE_COPIES.store(0, std::sync::atomic::Ordering::Relaxed);
        let worker = Arc::new(ScriptThread::start().unwrap());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        worker.park_until(entered_tx, release_rx).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let (done_tx, done_rx) = mpsc::channel();
        let mut joins = Vec::new();
        for index in 0..4 {
            let worker = Arc::clone(&worker);
            let done_tx = done_tx.clone();
            joins.push(thread::spawn(move || {
                super::COUNT_SOURCE.with(|flag| flag.set(true));
                let source = b"return 1";
                let result = if index == 0 {
                    worker.eval(source).map(|_| ())
                } else if index == 1 {
                    worker.memory_host(source).map(|_| ())
                } else if index == 2 {
                    worker.memory_pair(source).map(|_| ())
                } else {
                    worker.memory_fault(source).map(|_| ())
                };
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
        let copies_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while super::SOURCE_COPIES.load(std::sync::atomic::Ordering::Relaxed) < 1 {
            if std::time::Instant::now() >= copies_deadline {
                break;
            }
            thread::yield_now();
        }
        assert_eq!(
            super::SOURCE_COPIES.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert!(done_rx.recv_timeout(Duration::from_millis(50)).is_err());

        let huge = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        assert!(matches!(worker.eval(&huge), Err(ExecError::Chunk)));
        assert!(matches!(worker.memory_grow(&huge), Err(ExecError::Chunk)));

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

    /// Sends the release on drop so a failed assertion cannot leave the worker parked.
    struct Release(Option<mpsc::Sender<()>>);

    impl Release {
        fn go(&mut self) {
            if let Some(sender) = self.0.take() {
                let _ = sender.send(());
            }
        }
    }

    impl Drop for Release {
        fn drop(&mut self) {
            self.go();
        }
    }

    #[test]
    fn a_full_command_queue_is_refused_before_the_source_is_copied() {
        let mut thread = ScriptThread::start().unwrap();
        let mut release = Release(Some(thread.hold().unwrap()));
        let mut waiting = Vec::new();
        for _ in 0..COMMAND_QUEUE {
            let (done_tx, done_rx) = mpsc::channel();
            thread
                .enqueue(Job::Pending { done: done_tx }, false)
                .unwrap();
            waiting.push(done_rx);
        }
        let rejected = thread.run_script(b"default{state_entry(){}}", true);
        assert!(matches!(rejected, Err(ExecError::Backlog)));
        let oversize = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        assert!(matches!(thread.eval(&oversize), Err(ExecError::Chunk)));
        release.go();
        for done in waiting {
            let _ = done.recv();
        }
        thread.stop().unwrap();
    }
}
