# ferroan-testkit

Dev-only test helpers. The crate is never a normal dependency: every crate reaches it through `[dev-dependencies]`.

`TempDir` creates a unique folder under the system temp directory (`<temp>/<prefix>-<pid>-<nanos>-<sequence>`) and removes the folder, with everything inside, when the guard is dropped, including while a panicking test unwinds. Tests hold the guard for the whole test and declare it first, so stores, pools and file handles opened inside the folder close before the folder is removed. Creation panics with the path when scratch space is unavailable; removal retries three times for transient Windows sharing violations and then warns on stderr instead of panicking inside a drop.

`cargo test --workspace` leaves nothing new in the temp folder when every test that writes scratch space holds a guard.