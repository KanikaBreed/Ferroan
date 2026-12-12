// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q505's list-walk refusal — the arena registry's raise surfaces (D181's
//! Notes, settled by Q505) that no recording carries. The pin caps no list,
//! so the GLTF recording holds no refused call, and the frame's replays
//! drive only the walk's successes. The registry exists for these raises: a
//! longjmp crosses the walk's arena without running its destructor, so
//! every raise the shim controls drains the registry before it fires, and
//! the next list call's entry drain frees whatever a raise the shim cannot
//! intercept left behind. A drain that missed an arena, or freed one twice,
//! would pass every other test in the workspace.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::{ScheduleError, ScriptThread};

/// The walk's refusal text for a list past its budget — the depth crossing
/// and the byte overflow share it, the limit that tripped being the
/// readout's and not the text's — and the dispatch's own refusal of a call
/// the boundary let through: a scheduled session has no part to answer from
/// (executor.cpp's `populate_print` note).
const LIST_REFUSAL: &str = "scene function: the list argument is past its budget";
const NO_HOST: &str = "scene call without a host: the script is not a region script";

/// The pcall'd depth crossing: the refusal's text reaches the script, the
/// script lives on past it, and one wrap past the cap's sixteen is what the
/// list carries.
const PCALL_REFUSAL: &[u8] = b"local deep = {1}\nfor i = 1, 17 do deep = {deep} end\nlocal ok, err = pcall(ll.SetLinkGLTFOverrides, 1, 1, deep)\nprint(\"deep17=\" .. tostring(ok) .. \"|\" .. tostring(err))\nprint(\"lived\")";

/// The same crossing bare: the run stops at the call, as a pin's kill stops
/// a script. The fault the run returns is the engine's generic stop text;
/// the walk's own is the pcall'd run's to carry, and the readout's depth
/// report is what tells this death from the dispatch's no-host one a passed
/// walk would have raised instead.
const BARE_REFUSAL: &[u8] = b"print(\"before\")\nlocal deep = {1}\nfor i = 1, 17 do deep = {deep} end\nll.SetLinkGLTFOverrides(1, 1, deep)\nprint(\"never\")";

/// The boundary pair and the rebuild: sixteen wraps walk through to the
/// dispatch — the no-host refusal, not the walk's — and the flat list behind
/// them does the same. Both calls run on the thread the kills above died
/// on, over the registry it left emptied.
const BOUNDARY_SOURCE: &[u8] = b"local deep = {1}\nfor i = 1, 16 do deep = {deep} end\nlocal ok, err = pcall(ll.SetLinkGLTFOverrides, 1, 1, deep)\nprint(\"deep16=\" .. tostring(ok) .. \"|\" .. tostring(err))\nlocal ok2, err2 = pcall(ll.SetLinkGLTFOverrides, 1, 1, {6, 0.5})\nprint(\"after=\" .. tostring(ok2) .. \"|\" .. tostring(err2))";

/// The ferroan-diag count the scene-list depth limit's refusals carry, zero
/// before the first (the readout's own line shape).
fn depth_hits() -> u64 {
    let needle = "ferroan_limit_hits_total{limit=\"script.scene-list-depth\",action=\"refuse\"} ";
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(needle))
        .and_then(|count| count.parse().ok())
        .unwrap_or(0)
}

/// The depth crossing is the script-reachable refusal, and the quanta entry
/// is the harness that can reach it: the LSL compiler refuses a list literal
/// that holds another list ("Lists may not contain other lists") and no LSL
/// constructor nests one, the region-start entry compiles LSL only, and the
/// `run_script` environment carries no scene bindings at all — while quanta
/// runs Lua, whose tables are the engine's lists, with `register_scene`
/// installed (executor.cpp's `populate_print`). The byte overflow is no
/// script's: its 16,384 elements sit far above the engine's own 128 KiB
/// script memory limit, which stops any script-built list that could ride it
/// first (docs/LIMITS.md, `script.scene-list-bytes`), and the engine's
/// readers' raises need a value the type systems cannot pass — the walk's
/// branches read each element with the reader its own type selects, a key's
/// text is never checked for shape, and a non-list argument fails LSL's
/// type check before the call.
///
/// The three runs pin the registry's discipline in order: the pcall'd
/// crossing carries the walk's own text to the script and reports the depth
/// limit once; the bare crossing stops the script at the call and reports
/// once more; and the boundary pair — sixteen wraps inside the cap, the flat
/// list after the kills — runs the entry drain over the emptied registry
/// (a drain that freed without clearing would double-free at that entry and
/// abort the process here) and rebuilds the walk, the dispatch's no-host
/// refusal proving the rebuilt walk carried its lists through. What this
/// cannot show is a leak alone, which is a sanitiser's finding and not a
/// behaviour's, and a stranded second arena, which no script can build: no
/// binding carries two list arguments. The normal path's free is covered
/// where calls complete — the frame's root and linkset replays.
#[test]
fn the_refused_list_stops_the_script_and_the_next_call_rebuilds_the_walk() {
    let mut worker = ScriptThread::start().expect("the script thread starts");
    let before = depth_hits();

    // The pcall'd crossing: the walk's text reaches the script, the script
    // lives on, and the depth limit reports exactly once.
    let refused = worker
        .run_quanta(PCALL_REFUSAL, 0.001, 1.0)
        .expect("the refused run recorded");
    let lines: Vec<&str> = refused.printed.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "the pcall'd run printed {:?}",
        refused.printed
    );
    assert!(
        lines[0].contains("deep17=false") && lines[0].contains(LIST_REFUSAL),
        "the pcall'd refusal does not carry the walk's text: {}",
        lines[0]
    );
    assert_eq!(
        lines[1], "lived",
        "the script did not live past the refusal: {:?}",
        refused.printed
    );
    assert_eq!(
        depth_hits(),
        before + 1,
        "the refusal did not report the depth limit exactly once"
    );

    // The bare crossing: the run stops at the call. Its fault is the
    // engine's generic stop text — the walk's own is the pcall'd run's to
    // carry — so the readout is what pins this death as the refusal's: a
    // walk that let the list through would have died at the dispatch's
    // no-host raise instead, and that raise reports no limit.
    match worker.run_quanta(BARE_REFUSAL, 0.001, 1.0) {
        Err(ScheduleError::Engine(_)) => {}
        other => panic!("the bare refusal did not stop the script: {other:?}"),
    }
    assert_eq!(
        depth_hits(),
        before + 2,
        "the bare refusal did not report the depth limit once more"
    );

    // The boundary pair and the rebuild, on the thread the kills died on.
    let boundary = worker
        .run_quanta(BOUNDARY_SOURCE, 0.001, 1.0)
        .expect("the boundary run recorded");
    let lines: Vec<&str> = boundary.printed.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "the boundary run printed {:?}",
        boundary.printed
    );
    assert!(
        lines[0].contains("deep16=false") && lines[0].contains(NO_HOST),
        "the sixteen-deep list did not walk through to the dispatch's refusal: {}",
        lines[0]
    );
    assert!(
        lines[1].contains("after=false") && lines[1].contains(NO_HOST),
        "the follow-up call's refusal is not the dispatch's no-host text: {}",
        lines[1]
    );
    assert_eq!(
        depth_hits(),
        before + 2,
        "the boundary pair crossed a limit"
    );

    worker.stop().expect("the thread stops");
}
