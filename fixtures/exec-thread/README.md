# Exec thread fixtures

The saved-thread fixtures of the pinned `slua` engine: `secondlife/slua` at
`a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1` (the SLua pin in
[docs/REFERENCES.md](../../docs/REFERENCES.md)), taken from that tree's
`tests/conformance/exec/` directory. There the `SLExecutor golden fixtures`
test (`tests/SLGoldenFixtures.test.cpp`, the case at 451) restores every
committed state its build claims to read, serializes it again immediately,
runs the scenario's verify and serializes once more at the end, so a state
written by an older build keeps working. Each file is copied byte for byte;
`digest.sha256` covers every file here, `verify-excerpt.cpp` included.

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
each payload onto its asset through the shim's `restoreState`, compare the
restored registers with what the pinned engine's own semantics leave, run the
scenario's verify through dispatch and resume, serialize the thread at both
of the pinned test's points, and re-open both re-serialized payloads: the
immediately-saved one through the whole verify again (registers and printed
lines equal to the first restore's), the after-the-verify one through its
registers and a clean dispatch.

## Where each expectation comes from

`verify-excerpt.cpp` is the pinned golden test's per-scenario verify
expectations, committed as the provenance fixture: the four scenarios'
`kGoldenScenarios` table entries, copied unchanged from
`tests/SLGoldenFixtures.test.cpp` at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`
(the header of that file names the source and the pin). It is checkable
against the reference by diffing it against those lines of the pinned tree;
`digest.sha256` covers it, so a swapped or edited copy fails the digest test.

What the pinned verify checks, and what the Rust tests carry over:

- Every scenario's verify dispatches `LSLEvent::MovingStart` and compares the
  host's whole print capture (`checkCapture`). The Rust tests assert the same
  lines — `counter ok / table ok / buffer ok / vector ok / coroutine ok /
  upvalue ok` for `between-handlers`, `counter ok` for
  `between-handlers-lsl`, `done ok` for the two suspended scenarios — and
  `the_verify_literals_match_the_pinned_excerpt` reads those lines back out
  of the excerpt and compares them, so a changed literal or a swapped excerpt
  fails. The dispatched event is the excerpt's `MovingStart`; the test
  cross-checks that too.
- `between-handlers-lsl`'s verify checks `getCurrentState() == 0` and
  `getCurrentEvents() == 0` through the registers; the Rust tests assert both
  for that scenario and for the others, where the values follow from the same
  engine semantics the excerpt's arrange lambdas run.
- The two suspended scenarios' verifies require `isHandlerActive()` before
  resuming; the Rust tests assert `handler_active` through the registers the
  open reads back. `yielded-main`'s verify additionally checks
  `isMainFunctionComplete()`; the shim does not expose that register, so the
  Rust tests do not check it — the resume answering Ok and the completed sum
  are what the harness can check. This is the one pinned assertion the Rust
  tests do not carry over.

The handler registers themselves — `current_handler`, `sticky_handler`,
`current_events`, `current_state`, the sleep — are not checked by the pinned
verify beyond what is named above; the Rust tests compare them against what
the pinned engine's semantics leave, derived from `Script::loadDefaultState`
(both handler registers take the `StateEntry` bit, `Script.cpp` 239-240),
`Script::callEventHandler` (the dispatched event's bit goes to both registers
and is cleared from `current_events`, `Script.cpp` 349-350),
`destroyHandlerThread` (a completed handler zeroes `current_handler` and
leaves `sticky_handler`, `Script.cpp` 601-608) and the event registry
(`LSLBuiltins.h` `LUAU_LSL_EVENTS`: `StateEntry` is event 1, `MovingStart`
event 29). The constants in the test file carry the same citations.

## Licence

The `slua` tree is MIT, named by its `LICENSE.txt`; see
[licenses/slua-MIT.txt](../../licenses/slua-MIT.txt). The scenario fixtures
are data the pinned tree ships; they are not copied code and carry no notice
of their own. `verify-excerpt.cpp` is copied code from the pinned tree under
that same MIT licence; its header names the source file and the revision.