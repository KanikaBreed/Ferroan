// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Dev-only test helpers shared by every crate in the workspace.
//!
//! [`TempDir`] creates a unique folder under the system temp directory and
//! removes it, with everything inside, when the guard is dropped, including
//! when the test panics. Removal waits, with a bounded deadline, for a file
//! handle the test closed to let go of the folder: a database handle can
//! outlive the close that should have released it. Tests that need scratch
//! space hold a guard for the whole test so `cargo test` leaves nothing
//! behind in the temp folder, and verify the folder is gone with
//! [`TempDir::assert_removed`] once the test's pools are closed.
//!
//! [`caught`] runs a database test body and catches a panic raised inside
//! it, so the test's teardown — closing the pool with a real await, then
//! [`TempDir::assert_removed`] — runs on the failing path as well as the
//! passing one, and the test re-raises the body's panic afterwards. A pool
//! closed without the runtime that owns it waits forever for sqlx's
//! connection-return tasks, which run only when the runtime gets control,
//! so a teardown that races an unwinding test can never finish.

use std::any::Any;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long removal waits for a file handle to let go of the folder. The
/// wait is bounded: a handle that never closes must warn, not hang the test.
const REMOVAL_WAIT: Duration = Duration::from_secs(5);

/// How long removal sleeps between attempts while the wait runs.
const REMOVAL_STEP: Duration = Duration::from_millis(50);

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

    /// Drop the guard and fail the test when the folder is still there.
    ///
    /// Call it after the test has closed every pool and handle the folder
    /// holds: the removal runs here, with the guard's bounded wait for the
    /// file handles to close, and the folder must be gone when the call
    /// returns. A test that reaches this line with a handle still open fails
    /// with the path instead of leaving the folder behind unnoticed.
    pub fn assert_removed(self) {
        let path = self.path.clone();
        drop(self);
        assert!(
            !path.exists(),
            "the test folder {} is still present after its guard dropped",
            path.display()
        );
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Removal runs while a panicking test unwinds, so a failed assertion
        // still leaves nothing behind. A sharing violation means a file
        // handle is still closing — the driver's worker can release the file
        // after the close that should have closed it — so wait for the
        // handles with a bounded deadline instead of giving up after a few
        // tries, and warn instead of panicking inside a drop.
        let deadline = Instant::now() + REMOVAL_WAIT;
        loop {
            match std::fs::remove_dir_all(&self.path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => {
                    if Instant::now() >= deadline {
                        eprintln!(
                            "the test folder {} was not removed after waiting {}s for its file handles to close: {error}",
                            self.path.display(),
                            REMOVAL_WAIT.as_secs()
                        );
                        return;
                    }
                    std::thread::sleep(REMOVAL_STEP);
                }
            }
        }
    }
}

/// A test body whose panic is caught at the poll boundary.
///
/// Created by [`caught`]. The future resolves to the body's output, or to
/// `Err` with the payload of the panic raised inside the body's poll. Once
/// it resolves to `Ready` the body is dropped and never polled again.
pub struct Caught<T> {
    inner: Pin<Box<dyn Future<Output = T> + 'static>>,
}

impl<T> Future for Caught<T>
where
    T: 'static,
{
    type Output = Result<T, Box<dyn Any + Send>>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The boxed body is pinned inside its box, and this wrapper is Unpin
        // — its only field is the pinned box — so the pin the executor hands
        // here gives plain field access and no projection is needed.
        let mut inner = self.inner.as_mut();
        // A panic raised inside the body's poll is caught here instead of
        // unwinding through the test, so the test's teardown runs with the
        // runtime still able to drive its tasks. The `AssertUnwindSafe`
        // covers the body's own state, which a panic can leave mid-update;
        // the body is dropped when this wrapper drops, and the poll that
        // raised is never retried.
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.as_mut().poll(cx)));
        match outcome {
            Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(payload) => Poll::Ready(Err(payload)),
        }
    }
}

/// Run a test body and catch a panic raised inside it.
///
/// Database tests wrap their body in this helper so a failed assertion
/// cannot skip the teardown: the test awaits the [`Caught`] future, closes
/// its pool with a real await — the runtime is still the test's own and
/// drives sqlx's connection-return tasks — verifies its temp folder is
/// gone with [`TempDir::assert_removed`], and only then re-raises the
/// panic payload with [`std::panic::resume_unwind`] so the test still fails
/// with the body's own assertion.
///
/// The body owns everything it uses (the future is boxed as `'static`); it
/// does not need to be `Send`, and it may borrow its own owned values
/// across await points — the boxed future is pinned, so a self-referential
/// body is fine.
pub fn caught<T>(body: impl Future<Output = T> + 'static) -> Caught<T>
where
    T: 'static,
{
    let inner: Pin<Box<dyn Future<Output = T> + 'static>> = Box::pin(body);
    Caught { inner }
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

    #[test]
    fn assert_removed_passes_once_the_guard_has_dropped() {
        let dir = TempDir::new("ferroan-testkit-removed");
        std::fs::write(dir.path().join("inside.txt"), b"x").unwrap();
        dir.assert_removed();
    }

    /// Poll a future to its first `Ready` without an executor. The loop
    /// re-polls with `yield_now` between polls, so a body that yields
    /// `Pending` — `caught_catches_a_panic_raised_after_an_await_point`
    /// does — stays correct even though the waker is a no-op.
    fn drive_to_ready<T>(body: impl Future<Output = T>) -> T {
        let mut pinned = std::pin::pin!(body);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        for _ in 0..1000 {
            if let Poll::Ready(value) = pinned.as_mut().poll(&mut cx) {
                return value;
            }
            std::thread::yield_now();
        }
        panic!("the future never became ready");
    }

    #[test]
    fn caught_passes_a_completing_body_output_through() {
        let outcome = drive_to_ready(caught(async { 7 }));
        assert_eq!(outcome.unwrap(), 7);
    }

    #[test]
    fn caught_returns_the_panic_payload_instead_of_unwinding() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let outcome = drive_to_ready(caught(async move {
            sender.send("reached the body").unwrap();
            panic!("intentional");
        }));
        assert_eq!(receiver.recv().unwrap(), "reached the body");
        let payload = outcome.unwrap_err();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
        assert_eq!(message, Some("intentional"));
    }

    /// A future that answers `Pending` on its first poll and `Ready` on the
    /// next, so a body awaiting it is polled across the poll boundary.
    struct ResumeOnce {
        done: bool,
    }

    impl std::future::Future for ResumeOnce {
        type Output = ();

        fn poll(self: std::pin::Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
            // `ResumeOnce` holds only a `bool`, so it is `Unpin` and the pin
            // gives plain field access.
            let this = self.get_mut();
            if this.done {
                Poll::Ready(())
            } else {
                this.done = true;
                Poll::Pending
            }
        }
    }

    #[test]
    fn caught_catches_a_panic_raised_after_an_await_point() {
        // The body awaits a future that yields `Pending` once: the first
        // poll parks it, `drive_to_ready` re-polls, and the panic lands on
        // the poll that resumes. A wrapper that only caught the first poll's
        // panics would let this one unwind and fail the test.
        let outcome = drive_to_ready(caught(async {
            ResumeOnce { done: false }.await;
            panic!("intentional");
        }));
        let payload = outcome.unwrap_err();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
        assert_eq!(message, Some("intentional"));
    }

    #[test]
    fn the_caught_payload_can_be_resumed_to_fail_the_test() {
        let outcome = drive_to_ready(caught::<()>(async {
            panic!("intentional");
        }));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Err(payload) = outcome {
                std::panic::resume_unwind(payload);
            }
        }));
        assert!(result.is_err());
    }
}
