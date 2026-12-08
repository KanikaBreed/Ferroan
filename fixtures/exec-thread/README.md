# Exec thread fixtures

The saved-thread fixtures of the pinned `slua` engine: `secondlife/slua` at
`a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1` (the SLua pin in
[docs/REFERENCES.md](../../docs/REFERENCES.md)), taken from that tree's
`tests/conformance/exec/` directory. There the `SLExecutor golden fixtures`
test (`tests/SLGoldenFixtures.test.cpp`, the case at 451) restores every
committed state its build claims to read and runs the scenario's verify
against it, so a state written by an older build keeps working. Each file is
copied byte for byte; `digest.sha256` covers every file here.

Each scenario directory holds the scenario's `source.lua` or `source.lsl`,
the compiled asset the engine saved the state from (`exec3.0-ares7.0.sluac`,
the name carries the `Script` fingerprint `EXEC 3.0` and the ares format
`7.0`), and the `serializeState` payload itself
(`exec3.0-ares7.0.state`). The payload is the executor state only: sleep,
memory limit, fault, the state registers and the thread blob written by
`eris_serialize_thread`. Host state is not in it (P4.27b).

Four scenarios are kept, the small ones that need no test-only global and no
VM-internal introspection:

- `between-handlers`: an SLua script resting between handlers, with a table,
  a buffer, a vector, a coroutine suspended inside its yield and a closure
  upvalue that kept counting. The verify dispatches `moving_start` and checks
  every observable survived: `counter ok`, `table ok`, `buffer ok`,
  `vector ok`, `coroutine ok`, `upvalue ok`.
- `yielded-main`: an SLua main function suspended mid-loop. The verify
  resumes it to completion, then checks `done ok` through `moving_start`.
- `between-handlers-lsl`: an LSL script resting between handlers, its
  `state_entry` already run. The verify checks `counter ok` through
  `moving_start`.
- `yielded-handler-lsl`: an LSL `state_entry` suspended mid-loop. The verify
  resumes the handler in flight to completion, then checks `done ok` through
  `moving_start`.

The tree's other scenarios stay there: `yielded-handler` and `yielded-stdlib`
call the test-only `preempt`/`arm_stdlib_yield` globals and `yielded-stdlib`
additionally checks suspended-frame phases through VM internals, and the
`errored-*` verifies call `reset()`, which is outside this row.

The Rust comparison tests
(`crates/ferroan-scripting/tests/exec_thread.rs`) check the digest, restore
each payload onto its asset through the shim's `restoreState`, read the
restored registers, run the scenario's verify through dispatch and resume,
and serialize the thread again.

## Licence

The `slua` tree is MIT, named by its `LICENSE.txt`; see
[licenses/slua-MIT.txt](../../licenses/slua-MIT.txt). The fixtures are data
the pinned tree ships; they are not copied code and carry no notice of their
own.