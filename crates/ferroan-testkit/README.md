# ferroan-testkit

Dev-only test helpers. The crate is never a normal dependency: every crate reaches it through `[dev-dependencies]`.

`TempDir` creates a unique folder under the system temp directory (`<temp>/<prefix>-<pid>-<nanos>-<sequence>`) and removes the folder, with everything inside, when the guard is dropped, including while a panicking test unwinds. Tests hold the guard for the whole test and declare it first, so stores, pools and file handles opened inside the folder close before the folder is removed. A helper that returns a guard together with a store or pool puts the guard in the first element of its tuple return, so the destructuring binds it first and it drops last.

`TempDir::assert_removed` drops the guard and fails the test when the folder is still there; a test that closes its pools calls it after the close, so a handle left open fails the test with the path instead of leaving the folder behind unnoticed.

Close database pools with `ferroan_db::Pool::close`, a `ferroan_db::PoolCloser` or `ferroan_db::close_sqlx_pool` before the folder is removed. sqlx 0.8's own `Pool::close` can return with a connection still open, and on Windows that open file blocks the removal.

`caught` runs a database test body and catches a panic raised inside it at the poll boundary, so a failed assertion cannot skip the test's teardown. The test awaits the `Caught` future, closes the pool with a real await — the runtime is still the test's own and drives sqlx's connection-return tasks, which a close driven without the runtime waits forever on — and ends with `TempDir::finish(outcome)`. `finish` re-raises the body's panic first, so the test fails with the body's own assertion even when the folder could not be removed; when the body passed, it checks the folder like `assert_removed` and returns the body's output. The body owns everything it uses (the future is boxed as `'static`); it does not need to be `Send`, and it may borrow its own owned values across await points. A helper that returns a pool handle for the test to close clones it before the store takes ownership and returns it as the last element of the tuple.

Creation panics with the path when scratch space is unavailable. Removal retries for up to five seconds, sleeping fifty milliseconds between attempts, while a file in the folder is still open — a handle another process holds for a moment, such as a virus scanner — and then warns on stderr instead of panicking inside a drop.

`cargo test --workspace` leaves nothing new in the temp folder when every test that writes scratch space holds a guard.