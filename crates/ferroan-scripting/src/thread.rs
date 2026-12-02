// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The script thread.
//!
//! D6 gives the SLua engine its own thread, the same shape as the region frame
//! thread: a named `std::thread` that starts, parks until it is told to stop,
//! and is joined by its owner. This thread does not link Linden's engine and
//! does not run a script. The C interface over `Executor` is a later row.
//! The script account is updated on this thread. One command waits for its
//! reply, so the backlog does not grow.

use std::error::Error;
use std::fmt;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle, ThreadId};

use crate::stats::{RegionClock, ScriptAccount, ScriptWire, script_sim_stats_packet};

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
    /// The thread is not accepting another command.
    Stopped,
}

impl fmt::Display for ThreadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Spawn => "script thread did not start",
            Self::Ready => "script thread ended before it started",
            Self::Join => "script thread panicked",
            Self::Stopped => "script thread is not accepting a command",
        })
    }
}

impl Error for ThreadError {}

enum Job {
    Running(i32, SyncSender<ThreadId>),
    Execution {
        ticks: i64,
        frequency: i64,
        events: i32,
        reply: SyncSender<ThreadId>,
    },
    Clock {
        sim_fps: f32,
        time_dilation: f32,
        reply: SyncSender<ThreadId>,
    },
    Report {
        per_frame_factor: f32,
        update_time_factor: f32,
        reply: SyncSender<(ScriptWire, ThreadId)>,
    },
    Fps(SyncSender<(f32, ThreadId)>),
    Dilation(SyncSender<(f32, ThreadId)>),
    Stop,
}

/// One script thread.
///
/// [`Self::start`] returns after the thread is parked. [`Self::stop`] joins it.
/// Drop joins it too. There is one thread, and it is the only thread this
/// value starts. The account lives on that thread.
pub struct ScriptThread {
    name: String,
    worker: ThreadId,
    last: ThreadId,
    jobs: Option<SyncSender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl ScriptThread {
    /// Start the script thread and wait until it is parked.
    pub fn start() -> Result<Self, ThreadError> {
        let (jobs_tx, jobs_rx) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || worker(ready_tx, jobs_rx))
            .map_err(|_| ThreadError::Spawn)?;
        let (name, worker) = match ready_rx.recv() {
            Ok(ready) => ready,
            Err(_) => {
                let _ = thread.join();
                return Err(ThreadError::Ready);
            }
        };
        Ok(Self {
            name,
            worker,
            last: worker,
            jobs: Some(jobs_tx),
            thread: Some(thread),
        })
    }

    /// The thread that owns the account.
    pub fn worker_id(&self) -> ThreadId {
        self.worker
    }

    /// The thread that handled the previous command.
    pub fn last_thread(&self) -> ThreadId {
        self.last
    }

    /// The number of running scripts the harness reports. Stored on the worker.
    pub fn set_running(&mut self, count: i32) -> Result<(), ThreadError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send(Job::Running(count, reply_tx))?;
        self.last = reply_rx.recv().map_err(|_| ThreadError::Stopped)?;
        Ok(())
    }

    /// One frame's script ticks, converted once, plus the events dispatched
    /// in that frame. Zero events leave the event count unchanged.
    pub fn add_execution(
        &mut self,
        ticks: i64,
        frequency: i64,
        events: i32,
    ) -> Result<(), ThreadError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send(Job::Execution {
            ticks,
            frequency,
            events,
            reply: reply_tx,
        })?;
        self.last = reply_rx.recv().map_err(|_| ThreadError::Stopped)?;
        Ok(())
    }

    /// Store the frame's sim FPS and physics dilation. This crate does not
    /// compute either value. The scene copies them from the region report
    /// and the dilation window.
    pub fn set_region_clock(&mut self, clock: RegionClock) -> Result<(), ThreadError> {
        self.set_region_parts(clock.sim_fps, clock.time_dilation)
    }

    fn set_region_parts(&mut self, sim_fps: f32, time_dilation: f32) -> Result<(), ThreadError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send(Job::Clock {
            sim_fps,
            time_dilation,
            reply: reply_tx,
        })?;
        self.last = reply_rx.recv().map_err(|_| ThreadError::Stopped)?;
        Ok(())
    }

    /// `llGetRegionFPS`.
    pub fn region_fps(&mut self) -> Result<f32, ThreadError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send(Job::Fps(reply_tx))?;
        let (value, id) = reply_rx.recv().map_err(|_| ThreadError::Stopped)?;
        self.last = id;
        Ok(value)
    }

    /// `llGetRegionTimeDilation`.
    pub fn region_time_dilation(&mut self) -> Result<f32, ThreadError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send(Job::Dilation(reply_tx))?;
        let (value, id) = reply_rx.recv().map_err(|_| ThreadError::Stopped)?;
        self.last = id;
        Ok(value)
    }

    /// The three script stats. Script time and the event count reset.
    pub fn report(
        &mut self,
        per_frame_factor: f32,
        update_time_factor: f32,
    ) -> Result<ScriptWire, ThreadError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send(Job::Report {
            per_frame_factor,
            update_time_factor,
            reply: reply_tx,
        })?;
        let (wire, id) = reply_rx.recv().map_err(|_| ThreadError::Stopped)?;
        self.last = id;
        Ok(wire)
    }

    /// Report, then the `SimStats` datagram a viewer would parse.
    ///
    /// The returned bytes are the packet `SendSimStats` queues. The circuit
    /// has not stamped a sequence.
    pub fn sim_stats_datagram(
        &mut self,
        per_frame_factor: f32,
        update_time_factor: f32,
    ) -> Result<Vec<u8>, ThreadError> {
        let wire = self.report(per_frame_factor, update_time_factor)?;
        Ok(script_sim_stats_packet(&wire))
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

    fn send(&self, job: Job) -> Result<(), ThreadError> {
        self.jobs
            .as_ref()
            .ok_or(ThreadError::Stopped)?
            .send(job)
            .map_err(|_| ThreadError::Stopped)
    }
}

fn worker(ready: mpsc::Sender<(String, ThreadId)>, jobs: Receiver<Job>) {
    let name = thread::current().name().unwrap_or(THREAD_NAME).to_owned();
    let id = thread::current().id();
    if ready.send((name, id)).is_err() {
        return;
    }
    let mut account = ScriptAccount::new();
    loop {
        match jobs.recv() {
            Ok(Job::Running(count, reply)) => {
                account.set_running(count);
                let _ = reply.send(thread::current().id());
            }
            Ok(Job::Execution {
                ticks,
                frequency,
                events,
                reply,
            }) => {
                account.add_execution(ticks, frequency, events);
                let _ = reply.send(thread::current().id());
            }
            Ok(Job::Clock {
                sim_fps,
                time_dilation,
                reply,
            }) => {
                account.set_region_clock(sim_fps, time_dilation);
                let _ = reply.send(thread::current().id());
            }
            Ok(Job::Report {
                per_frame_factor,
                update_time_factor,
                reply,
            }) => {
                let wire = account.report(per_frame_factor, update_time_factor);
                let _ = reply.send((wire, thread::current().id()));
            }
            Ok(Job::Fps(reply)) => {
                let _ = reply.send((account.region_fps(), thread::current().id()));
            }
            Ok(Job::Dilation(reply)) => {
                let _ = reply.send((account.region_time_dilation(), thread::current().id()));
            }
            Ok(Job::Stop) | Err(_) => break,
        }
    }
}

impl Drop for ScriptThread {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
