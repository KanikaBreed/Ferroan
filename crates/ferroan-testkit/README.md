# ferroan-testkit

Dev-only test helpers. The crate is never a normal dependency: every crate reaches it through `[dev-dependencies]`.

`TempDir` creates a unique folder under the system temp directory (`<temp>/<prefix>-<pid>-<nanos>-<sequence>`) and removes the folder, with everything inside, when the guard is dropped, including while a panicking test unwinds. Tests hold the guard for the whole test and declare it first, so stores, pools and file handles opened inside the folder close before the folder is removed. A helper that returns a guard together with a store or pool puts the guard in the first element of its tuple return, so the destructuring binds it first and it drops last.

`TempDir::assert_removed` drops the guard and fails the test when the folder is still there; a test that closes its pools calls it after the close, so a handle left open fails the test with the path instead of leaving the folder behind unnoticed.

`caught` runs a database test body and catches a panic raised inside it at the poll boundary, so a failed assertion cannot skip the test's teardown. The test awaits the `Caught` future, closes the pool with a real await — the runtime is still the test's own and drives sqlx's connection-return tasks, which a close driven without the runtime waits forever on — verifies the temp folder with `assert_removed`, and only then re-raises the panic payload with `std::panic::resume_unwind`, so the test still fails with the body's own assertion. The body owns everything it uses (the future is boxed as `'static`); it does not need to be `Send`, and it may borrow its own owned values across await points. A helper that returns a pool handle for the test to close clones it before the store takes ownership and returns it as the last element of the tuple.

Creation panics with the path when scratch space is unavailable. Removal waits up to five seconds, sleeping fifty milliseconds between attempts, for a file handle the test closed to let go of the folder — a database handle can outlive the close that should have released it, and Windows reports a sharing violation until then — and then warns on stderr instead of panicking inside a drop.

`cargo test --workspace` leaves nothing new in the temp folder when every test that writes scratch space holds a guard.