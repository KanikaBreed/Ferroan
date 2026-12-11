// Excerpt of the pinned slua engine's golden fixtures test, kept as the
// provenance fixture for crates/ferroan-scripting/tests/exec_thread.rs: the
// four scenarios' table entries verbatim, so the Rust test's expected
// registers and printed lines can be checked against what the pinned
// verify actually expects.
//
// Source: tests/SLGoldenFixtures.test.cpp, the kGoldenScenarios table
//   secondlife/slua @ a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1
// The slua tree is MIT, named by its LICENSE.txt (Copyright (c) 2025 Linden
// Lab, Copyright (c) 2019-2026 Roblox Corporation, Copyright (c) 1994-2019
// Lua.org, PUC-Rio); see licenses/slua-MIT.txt in this repository. The
// entries below are copied unchanged. The table's other five scenarios stay
// in the pinned tree; fixtures/exec-thread/README.md names why they are not
// kept here.
//
// The load case this table serves (the "SLExecutor golden fixtures" case,
// the one at line 451 of the source file) restores each committed state,
// serializes it again immediately, runs the scenario's verify, and serializes
// once more at the end.
    {"between-handlers",
        [](TestScript& ts)
        {
            ts.start();
        },
        [](TestScript& ts)
        {
            dispatch(ts.exec, LSLEvent::MovingStart);
            checkCapture(ts.host.printed, {"counter ok", "table ok", "buffer ok", "vector ok", "coroutine ok", "upvalue ok"});
        }},
    {"yielded-main",
        [](TestScript& ts)
        {
            ts.loadDefaultState();
            ts.host.clock_step = 0.001;
            resume(ts.exec, 0.005, HandlerRunStatus::Preempted);
        },
        [](TestScript& ts)
        {
            // Main was suspended mid-loop, so it has to finish before anything
            // can be dispatched over it
            REQUIRE(ts.exec.isHandlerActive());
            resumeToCompletion(ts.exec, 1.0);
            CHECK(ts.exec.isMainFunctionComplete());
            dispatch(ts.exec, LSLEvent::MovingStart);
            checkCapture(ts.host.printed, {"done ok"});
        }},
    {"between-handlers-lsl",
        [](TestScript& ts)
        {
            ts.start();
            dispatch(ts.exec, LSLEvent::StateEntry);
        },
        [](TestScript& ts)
        {
            CHECK(ts.exec.getCurrentState() == 0);
            CHECK(ts.exec.getCurrentEvents() == 0);
            dispatch(ts.exec, LSLEvent::MovingStart);
            checkCapture(ts.host.printed, {"counter ok"});
        }},
    {"yielded-handler-lsl",
        [](TestScript& ts)
        {
            ts.start();
            ts.host.clock_step = 0.001;
            dispatch(ts.exec, LSLEvent::StateEntry, HandlerRunStatus::Preempted, nullptr, nullptr, 0.005);
        },
        [](TestScript& ts)
        {
            REQUIRE(ts.exec.isHandlerActive());
            resumeToCompletion(ts.exec, 1.0);
            dispatch(ts.exec, LSLEvent::MovingStart);
            checkCapture(ts.host.printed, {"done ok"});
        }},
