// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `cargo xtask frame-split split-region` — Q795d's move out of
//! `crates/ferroan-region/src/main.rs`, the region binary's root, so the
//! record in `docs/found/Q795.md` can be re-run from a clean checkout.
//!
//! The command performs the three `main.rs` rows of the move map:
//!
//! - `circuit_dispatch`: `DispatchCtx`, `dispatch_circuits`, `dispatch` and
//!   `serve_agent` move to `crates/ferroan-region/src/circuit_dispatch.rs`,
//!   a pure move — every body byte-identical, every moved item widened to
//!   `pub(super)`, which is the visibility a private item of the crate root
//!   had before the move (the root is an ancestor of every module, so the
//!   scope is the whole binary and no one outside it).
//! - `scene_call`: `scene_call` and its eight conversion helpers move to
//!   `crates/ferroan-region/src/scene_call.rs`, the same pure move.
//! - `startup`: `serve` moves to `crates/ferroan-region/src/startup.rs`,
//!   split into one function per stage. This is the one place that is not a
//!   pure move: every statement keeps its text and its order inside its
//!   stage, the stage boundaries are the `STAGES` anchors below, what a
//!   stage needs arrives as a declared argument and what it makes leaves as
//!   a declared return value, and the driver at the top of the file calls
//!   the stages in order. No behaviour, log line or error text changes; the
//!   compiler is the check on the declarations, because a stage whose
//!   arguments do not cover its body does not build.
//!
//! `main.rs` keeps the two source-text tests that pin `serve`'s statements:
//! they read `startup.rs` instead of `main.rs` after the move, through the
//! one replacement below, applied to exactly the two occurrences and refused
//! on any other count. The root's own `use` block is re-cut for the move: a
//! name no root line reaches any more leaves the block, a name only the test
//! module reaches leaves it gated, and a child that needs a name the root no
//! longer holds plainly imports it itself. The rebindings the moved names
//! need are computed the way Q795b's are: counted over the cut text, gated
//! when only tests reach them.
//!
//! The command reads the working tree's `main.rs` and rewrites it plus the
//! child modules, so the move is a re-runnable command and not a hand edit.
//! The re-run works only while the branch carrying the move is unmerged,
//! against a main whose `main.rs` still holds the items: a merge round is
//! then take origin/main's `main.rs`, re-run `split-region all`, commit. The
//! command refuses a `main.rs` that already declares one of the areas'
//! modules, because such a file is the split image and holds nothing left to
//! cut. The formatter runs over the written files and only those, and any
//! failure after the pre-run images are captured puts every file back
//! exactly as the run found it, so a failed run leaves no half-split tree.
//! `--list` prints every top-level item with its range and `serve`'s stage
//! anchors with the line each one lands on, which is how a new area's rows
//! or a moved stage boundary are chosen.
//!
//! This task is not part of `cargo xtask check`; the record names the
//! commands and the window they were taken at.

use std::path::Path;
use std::process::{Command, ExitCode};

use crate::frame_split::{
    Item, Placed, count_refs, gated_test, moved_and_widened, neutralised_lines, repo_root, scan,
    workspace_edition,
};

/// The file the move reads and rewrites.
const REGION_MAIN: &str = "crates/ferroan-region/src/main.rs";

/// The line the Q795d declarations go after: the last line of the root's use
/// block, which the move re-cuts but does not relocate.
const DECL_ANCHOR: &str = "use uuid::Uuid;";

/// The visibility the move gives an item the crate root held privately: the
/// root is the ancestor of every module of the binary, so `pub(super)` in a
/// child of the root is the scope a private root item had, the whole binary
/// and no one outside it. An item that already carries a `pub` keeps the one
/// it has.
const WIDEN: &str = "pub(super) ";

/// One child module and the top-level items of `main.rs` that move into it.
/// An item is named by the `(kind, label)` the scan gives it: a `struct` or
/// an `enum` is kind `type`. A merge that adds an item to an area adds a row
/// here, and the command finds it wherever the file now holds it.
struct Area {
    /// The command's argument and the child module's name.
    name: &'static str,
    /// The child module's path, beside `main.rs`.
    file: &'static str,
    /// The child file's module doc, one line per entry without its `//!`.
    doc: &'static [&'static str],
    /// Every top-level item that moves into this module.
    items: &'static [(&'static str, &'static str)],
}

/// Q795d's two pure-move areas, in the order the move map of
/// [docs/found/Q795.md](../../docs/found/Q795.md) lists them. The
/// `startup` row is not here: `serve` is not an item that moves whole, it is
/// cut into the stages below.
const AREAS: [Area; 2] = [
    Area {
        name: "circuit_dispatch",
        file: "crates/ferroan-region/src/circuit_dispatch.rs",
        doc: &[
            "The circuit dispatch: the context the agent sessions share, the",
            "task that answers one region's circuits, the bounded admission",
            "loop under it and one agent's session.",
            "",
            "Q795d moved these out of the region binary's `main.rs` and edited",
            "no body, so a feature that edits one of them lands here and not",
            "in `main.rs`, and a merge that changes one of them lands here too.",
            "The split command runs only against an unsplit `main.rs`: once the",
            "move has landed, main's `main.rs` declares this module and the",
            "command refuses it, so a later round resolves in the child",
            "modules, or restores the `main.rs` from before the declarations",
            "landed and re-runs `split-region all`. Every item is",
            "`pub(super)`, which is the visibility a private item of the crate",
            "root had before the move: the whole binary, and no one outside",
            "it. The measurement behind the split and the rest of the map are",
            "in [docs/found/Q795.md](../../../docs/found/Q795.md).",
        ],
        items: &[
            ("type", "DispatchCtx"),
            ("fn", "dispatch_circuits"),
            ("fn", "dispatch"),
            ("fn", "serve_agent"),
        ],
    },
    Area {
        name: "scene_call",
        file: "crates/ferroan-region/src/scene_call.rs",
        doc: &[
            "The scene-call dispatch: the match that posts one `SceneCall` to",
            "the frame and answers it, and the conversion helpers the match",
            "arms and the circuit's own calls read.",
            "",
            "Q795d moved these out of the region binary's `main.rs` and edited",
            "no body, so a feature that edits one of them lands here and not",
            "in `main.rs`, and a merge that changes one of them lands here too.",
            "The split command runs only against an unsplit `main.rs`: once the",
            "move has landed, main's `main.rs` declares this module and the",
            "command refuses it, so a later round resolves in the child",
            "modules, or restores the `main.rs` from before the declarations",
            "landed and re-runs `split-region all`. Every item is",
            "`pub(super)`, which is the visibility a private item of the crate",
            "root had before the move: the whole binary, and no one outside",
            "it. The measurement behind the split and the rest of the map are",
            "in [docs/found/Q795.md](../../../docs/found/Q795.md).",
        ],
        items: &[
            ("fn", "motion_of"),
            ("fn", "rez_of"),
            ("fn", "scene_call"),
            ("fn", "flag_of"),
            ("fn", "extra_of"),
            ("fn", "permissions_of"),
            ("fn", "appearances_of"),
            ("fn", "shape_of"),
            ("fn", "edits_of"),
        ],
    },
];

/// One argument of a stage function. The driver expression is read off the
/// type: `&mut T` passes `&mut name`, `&T` passes `&name`, and `T` passes
/// `name` by value.
struct Param {
    name: &'static str,
    ty: &'static str,
}

/// One stage of `serve`: the lines of its body from the anchor to the next
/// stage's anchor, wrapped in the declared function. The anchor is the exact
/// line, indentation included, that opens the stage in `serve`'s body; the
/// command takes the first occurrence at or after the previous stage's
/// anchor, so a line that repeats inside an earlier stage cannot take it.
/// The declarations are the move's whole contract: a stage whose body needs
/// a name no argument carries, or returns a name it never declared, does not
/// build, and the round fixes the declaration instead of the body.
struct Stage {
    /// The stage function's name in `startup.rs`.
    name: &'static str,
    /// The function's doc, one line per entry without its `///`.
    doc: &'static [&'static str],
    /// The first line of the stage's segment, indentation included.
    anchor: &'static str,
    /// The stage's arguments, in the order the driver passes them.
    params: &'static [Param],
    /// What the stage returns, in the order the driver binds them, each with
    /// its declared type. Empty only for the last stage, whose body ends in
    /// the expression `serve` ended in.
    outputs: &'static [(&'static str, &'static str)],
    /// Arguments whose binding the stage's own body must declare `mut`: the
    /// body reborrows them (`&mut config`, the select's arms) or reassigns
    /// them (the estate's write drive), and taking `&mut` of a binding or
    /// assigning to it needs the binding mutable. The driver's own binding
    /// mutability is computed from the calls, not from this list.
    mut_params: &'static [&'static str],
}

/// The child module's doc, one line per entry without its `//!`.
const STARTUP_DOC: &[&str] = &[
    "The region's startup: `serve` split into one function per stage, in the",
    "order the stages run, with the driver that calls them at the top of this",
    "file.",
    "",
    "Q795d moved these out of the region binary's `main.rs`. The stage split",
    "is the one place the move is not a pure one: every statement keeps its",
    "order inside its stage, and what a stage needs arrives as an argument",
    "and what it makes leaves as a return value, so no behaviour, log line",
    "or error text changed. The only text a stage body loses is a `mut` the",
    "split leaves unused once the mutable use moved to a later stage, and",
    "the command reports each one. A stage also declares",
    "`#[allow(clippy::needless_borrow)]`, because the frozen lines borrow",
    "names `serve` held owned and the stage takes them as references, the",
    "shape clippy reads as a needless borrow of the reference. The split",
    "command re-runs the move:",
    "`cargo xtask frame-split split-region all` reads an unsplit `main.rs`,",
    "cuts the areas' items and `serve`'s segments at the anchors in",
    "`xtask/src/region_split.rs`, and rewrites this file, its two siblings and",
    "`main.rs`; it refuses a `main.rs` that already declares the modules, so",
    "a later round resolves in the child modules, or restores the unsplit",
    "base and re-runs. The measurement behind the split and the rest of the",
    "map are in [docs/found/Q795.md](../../../docs/found/Q795.md).",
];

/// The comment the Q795d declarations carry in `main.rs`, one line per entry.
const DECL_DOC: [&str; 15] = [
    "// Q795d: the areas that moved out of this file, one child module per area.",
    "// Every item a move took out is `pub(super)` in its own, which is the",
    "// visibility a private item of the crate root had, and each is re-bound",
    "// below so this file's own code and its tests reach it by the name it had;",
    "// a name only the tests reach is gated, so a non-test build warns of",
    "// nothing. `serve` is in `startup`, split into one function per stage,",
    "// its statements and their order unchanged, less a `mut` keyword the",
    "// split leaves unused where the mutable use moved to a later stage. The",
    "// move is re-runnable only",
    "// while the branch carrying it is unmerged: `cargo xtask frame-split",
    "// split-region <area>` reads an unsplit `main.rs` and rewrites the child",
    "// modules from it, and refuses a file that already declares the areas'",
    "// modules, as this file does once the move has run; a later round resolves",
    "// in the child modules or restores the unsplit base and re-runs. The rest",
    "// of the map is in docs/found/Q795.md.",
];

/// The source-text slice the two `serve` tests take before the move, exactly
/// as `main.rs` holds it. The command replaces both occurrences with
/// `test_replacement_new()`, which reads the file the statements moved to and
/// slices the called stages' text in the driver's order, and refuses any
/// other count: a test the merge rewrote is a round's work, not the
/// command's guess.
const TEST_REPLACEMENT_OLD: &str = concat!(
    "        let source = include_str!(\"main.rs\");\n",
    "        let body = source\n",
    "            .split_once(\"async fn serve(\")\n",
    "            .expect(\"serve\")\n",
    "            .1\n",
    "            .split_once(\"async fn notify_startup(\")\n",
    "            .expect(\"notify_startup\")\n",
    "            .0;\n",
);

/// The replacement: the called stages' own text, in the driver's call order.
/// The first cut of it read the whole rest of `startup.rs` after the driver's
/// opening, which is wider than the startup path: a marker in code the driver
/// never calls would still pass. The builder names every stage of `STAGES`,
/// reads the driver's call sequence out of `serve`'s own body and concatenates
/// the called stages' text in that order, so a marker that leaves the startup
/// path, or arrives out of the order the driver runs, reddens both tests the
/// way it reddened them inside `serve`.
fn test_replacement_new() -> String {
    const TEMPLATE: &str = r#"        let source = include_str!("startup.rs");
        let rest = source.split_once("async fn serve(").expect("serve").1;
        // `serve` is the driver now: its body runs to the first brace at
        // column zero, and the stages below it are the moved body, one
        // function per stage. The slice the assertions read is the called
        // stages' own text in the driver's call order, so a marker that
        // leaves the startup path reddens the test.
        let (driver, below) = rest.split_once("\n}\n").expect("the driver's close");
        let mut calls: Vec<(usize, &str)> = [
__STAGE_LIST__
        ]
        .iter()
        .map(|stage| {
            let at = driver
                .find(&format!("{stage}("))
                .unwrap_or_else(|| panic!("{stage}: the driver does not call the stage"));
            (at, *stage)
        })
        .collect();
        calls.sort();
        let mut body = String::new();
        let mut rest_stages = below;
        for (_, stage) in &calls {
            let open = rest_stages
                .find(&format!("async fn {stage}("))
                .unwrap_or_else(|| panic!("{stage}: the stages do not hold it"));
            let after = &rest_stages[open..];
            let close = after.find("\n}\n").expect("the stage's close");
            body.push_str(&after[..close + 3]);
            body.push('\n');
            rest_stages = &after[close..];
        }
"#;
    let list: Vec<String> = STAGES
        .iter()
        .map(|s| format!("            \"{}\",", s.name))
        .collect();
    TEMPLATE.replace("__STAGE_LIST__", &list.join("\n"))
}

/// Q795d's stages of `serve`, in the order they run, with the arguments and
/// returns the declarations above fix. The types are the ones the file's own
/// expressions produce; the compiler is the check on them.
const STAGES: [Stage; 10] = [
    Stage {
        name: "stage_config",
        mut_params: &["config"],
        doc: &[
            "The region's opening: the log, the prioritization warning, the",
            "experience connector, the terrain and the stored settings.",
        ],
        anchor: "    let log_guard = ferroan_log::install(&config.logs)?;",
        params: &[Param {
            name: "config",
            ty: "&mut RegionConfig",
        }],
        outputs: &[
            ("log_guard", "ferroan_log::Guard"),
            ("terrain", "Option<Arc<TerrainFrame>>"),
            (
                "region_settings",
                "Option<Arc<ferroan_scene::RegionSettings>>",
            ),
        ],
    },
    Stage {
        name: "stage_environment",
        mut_params: &[],
        doc: &[
            "The region's environment: the simulator geometry and grid, the",
            "script walk's answer, the chat route, the backup worker, the",
            "environment module and the control plane.",
        ],
        anchor: "    // Q460: the simulator geometry and the neighbour grid the two",
        params: &[
            Param {
                name: "config",
                ty: "&mut RegionConfig",
            },
            Param {
                name: "terrain",
                ty: "&Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "region_settings",
                ty: "&Option<Arc<ferroan_scene::RegionSettings>>",
            },
        ],
        outputs: &[
            ("scripts_disabled", "bool"),
            (
                "start_chat",
                "Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>",
            ),
            ("object_backup", "Option<LiveBackup>"),
            ("environment_module", "ferroan_scene::EnvironmentModule"),
        ],
    },
    Stage {
        name: "stage_listeners",
        mut_params: &[],
        doc: &[
            "The shutdown watch, the meters, the circuit and the HTTP",
            "listeners, the remote-admin binds and the two startup",
            "notifications.",
        ],
        anchor: "    // Install handlers before registration. A termination received while the",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "terrain",
                ty: "&Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "start_chat",
                ty: "&Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>",
            },
        ],
        outputs: &[
            ("shutdown", "tokio::task::JoinHandle<std::io::Result<()>>"),
            ("meters", "Arc<RegionMeters>"),
            ("circuit", "CircuitServer"),
            ("listener", "TcpListener"),
            ("metrics_listener", "Option<TcpListener>"),
            ("remote_admin_shared", "Option<Arc<RemoteAdmin>>"),
            (
                "remote_admin_listener",
                "Option<(TcpListener, axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, SocketAddr>)>",
            ),
        ],
    },
    Stage {
        name: "stage_caps",
        mut_params: &[],
        doc: &[
            "The cap registry: the fetch and bake caps, the parcel,",
            "region-info, estate-access, inventory and experience caps, the",
            "media cap and the registry that composes them.",
        ],
        anchor: "    let fetch = Arc::new(FetchCaps::new(&config));",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "terrain",
                ty: "&Option<Arc<TerrainFrame>>",
            },
        ],
        outputs: &[
            ("fetch", "Arc<FetchCaps>"),
            ("caps", "CapsRegistry"),
            (
                "region_info_jobs",
                "mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>",
            ),
            (
                "region_info_inbox",
                "mpsc::Receiver<ferroan_region::region_info_write::RegionWriteJob>",
            ),
            ("region_info_gate", "Arc<OnceLock<StaffGate>>"),
            (
                "estate_access_context",
                "Arc<OnceLock<ferroan_region::estate_access::EstateContext>>",
            ),
            ("media", "Arc<ferroan_region::object_media::ObjectMedia>"),
        ],
    },
    Stage {
        name: "stage_workers",
        mut_params: &[],
        doc: &[
            "The simulation state and the region's workers: the admission",
            "queue, the thirteen worker tasks and the frame senders.",
        ],
        anchor: "    // A full child share must leave room for queued roots as well as running ones.",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "terrain",
                ty: "&Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "region_settings",
                ty: "&Option<Arc<ferroan_scene::RegionSettings>>",
            },
            Param {
                name: "scripts_disabled",
                ty: "bool",
            },
            Param {
                name: "start_chat",
                ty: "&Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>",
            },
            Param {
                name: "environment_module",
                ty: "ferroan_scene::EnvironmentModule",
            },
            Param {
                name: "circuit",
                ty: "&CircuitServer",
            },
            Param {
                name: "caps",
                ty: "&CapsRegistry",
            },
            Param {
                name: "fetch",
                ty: "&Arc<FetchCaps>",
            },
            Param {
                name: "media",
                ty: "&Arc<ferroan_region::object_media::ObjectMedia>",
            },
            Param {
                name: "meters",
                ty: "&Arc<RegionMeters>",
            },
            Param {
                name: "object_backup",
                ty: "&Option<LiveBackup>",
            },
        ],
        outputs: &[
            ("simulation", "SimulationState"),
            ("agents", "mpsc::Receiver<AcceptedAgent>"),
            ("child_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("take_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("buy_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("appearance_save", "Option<tokio::task::JoinHandle<()>>"),
            ("terrain_save", "Option<tokio::task::JoinHandle<()>>"),
            ("notecard_store", "Option<tokio::task::JoinHandle<()>>"),
            ("cross_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("rez_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("script_rez_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("give_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("remote_load_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("notecard_drive", "Option<tokio::task::JoinHandle<()>>"),
            ("region_write_drive", "Option<tokio::task::JoinHandle<()>>"),
        ],
    },
    Stage {
        name: "stage_estate",
        mut_params: &["region_write_drive"],
        doc: &[
            "The estate rows and the frame's installs: the parcel",
            "administrator, the region values, the region-info model, the",
            "terrain row, the handshake builder, the write worker and the",
            "water height.",
        ],
        anchor: "    let mut stored_estate = None;",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "simulation",
                ty: "&mut SimulationState",
            },
            Param {
                name: "terrain",
                ty: "&Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "region_settings",
                ty: "&Option<Arc<ferroan_scene::RegionSettings>>",
            },
            Param {
                name: "caps",
                ty: "&CapsRegistry",
            },
            Param {
                name: "region_info_gate",
                ty: "&Arc<OnceLock<StaffGate>>",
            },
            Param {
                name: "estate_access_context",
                ty: "&Arc<OnceLock<ferroan_region::estate_access::EstateContext>>",
            },
            Param {
                name: "region_info_inbox",
                ty: "mpsc::Receiver<ferroan_region::region_info_write::RegionWriteJob>",
            },
            Param {
                name: "region_write_drive",
                ty: "Option<tokio::task::JoinHandle<()>>",
            },
        ],
        outputs: &[("region_write_drive", "Option<tokio::task::JoinHandle<()>>")],
    },
    Stage {
        name: "stage_http",
        mut_params: &[],
        doc: &[
            "The status and console mounts, the currency attach and the",
            "three HTTP servers' tasks.",
        ],
        anchor: "    let status = StatusState::new(",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "terrain",
                ty: "&Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "log_guard",
                ty: "&ferroan_log::Guard",
            },
            Param {
                name: "meters",
                ty: "&Arc<RegionMeters>",
            },
            Param {
                name: "simulation",
                ty: "&SimulationState",
            },
            Param {
                name: "caps",
                ty: "&CapsRegistry",
            },
            Param {
                name: "region_info_jobs",
                ty: "&mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>",
            },
            Param {
                name: "remote_admin_shared",
                ty: "&Option<Arc<RemoteAdmin>>",
            },
            Param {
                name: "listener",
                ty: "TcpListener",
            },
            Param {
                name: "metrics_listener",
                ty: "Option<TcpListener>",
            },
            Param {
                name: "remote_admin_listener",
                ty: "Option<(TcpListener, axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, SocketAddr>)>",
            },
        ],
        outputs: &[
            ("http", "tokio::task::JoinHandle<std::io::Result<()>>"),
            ("stop_http", "oneshot::Sender<()>"),
            (
                "metrics_task",
                "Option<tokio::task::JoinHandle<std::io::Result<()>>>",
            ),
            ("stop_metrics", "Option<oneshot::Sender<()>>"),
            (
                "remote_admin_task",
                "Option<tokio::task::JoinHandle<std::io::Result<()>>>",
            ),
            ("stop_remote_admin", "Option<oneshot::Sender<()>>"),
        ],
    },
    Stage {
        name: "stage_register",
        mut_params: &["object_backup", "simulation"],
        doc: &[
            "The grid registration and, when it fails, the whole shutdown's",
            "abort cascade; the logins-enabled line when it holds.",
        ],
        anchor: "    let grid = GridClient::new(&config);",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "simulation",
                ty: "&mut SimulationState",
            },
            Param {
                name: "object_backup",
                ty: "&mut Option<LiveBackup>",
            },
            Param {
                name: "child_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "take_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "buy_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "appearance_save",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "terrain_save",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "notecard_store",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "cross_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "rez_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "script_rez_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "region_write_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "give_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "remote_load_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "notecard_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "http",
                ty: "&mut tokio::task::JoinHandle<std::io::Result<()>>",
            },
            Param {
                name: "stop_http",
                ty: "oneshot::Sender<()>",
            },
            Param {
                name: "metrics_task",
                ty: "&mut Option<tokio::task::JoinHandle<std::io::Result<()>>>",
            },
            Param {
                name: "stop_metrics",
                ty: "Option<oneshot::Sender<()>>",
            },
            Param {
                name: "remote_admin_task",
                ty: "&mut Option<tokio::task::JoinHandle<std::io::Result<()>>>",
            },
            Param {
                name: "stop_remote_admin",
                ty: "Option<oneshot::Sender<()>>",
            },
            Param {
                name: "terrain",
                ty: "Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "meters",
                ty: "&Arc<RegionMeters>",
            },
        ],
        outputs: &[
            ("grid", "GridClient"),
            ("terrain", "Option<Arc<TerrainFrame>>"),
            ("stop_http", "oneshot::Sender<()>"),
            ("stop_metrics", "Option<oneshot::Sender<()>>"),
            ("stop_remote_admin", "Option<oneshot::Sender<()>>"),
        ],
    },
    Stage {
        name: "stage_circuits",
        mut_params: &["shutdown", "http"],
        doc: &[
            "The circuit dispatch's spawn, the wait for the first of the",
            "shutdown signal, the HTTP server or the dispatcher to end, and",
            "the logout drain.",
        ],
        anchor: "    let (stop_circuits, stopped_circuits) = watch::channel(false);",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "circuit",
                ty: "CircuitServer",
            },
            Param {
                name: "terrain",
                ty: "Option<Arc<TerrainFrame>>",
            },
            Param {
                name: "agents",
                ty: "mpsc::Receiver<AcceptedAgent>",
            },
            Param {
                name: "simulation",
                ty: "&mut SimulationState",
            },
            Param {
                name: "caps",
                ty: "&CapsRegistry",
            },
            Param {
                name: "region_info_jobs",
                ty: "&mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>",
            },
            Param {
                name: "shutdown",
                ty: "&mut tokio::task::JoinHandle<std::io::Result<()>>",
            },
            Param {
                name: "http",
                ty: "&mut tokio::task::JoinHandle<std::io::Result<()>>",
            },
        ],
        outputs: &[
            ("outcome", "Result<(), RunError>"),
            ("terrain_hold", "Option<Arc<TerrainFrame>>"),
        ],
    },
    Stage {
        name: "stage_shutdown",
        mut_params: &["object_backup", "simulation", "http"],
        doc: &[
            "The shutdown: the workers' abort cascade, the deregistration,",
            "the three servers' joins, the chat route's close and the final",
            "backup, reported through `finish_region`.",
        ],
        anchor: "    if let Some(task) = child_drive.as_mut() {",
        params: &[
            Param {
                name: "config",
                ty: "&RegionConfig",
            },
            Param {
                name: "meters",
                ty: "&Arc<RegionMeters>",
            },
            Param {
                name: "grid",
                ty: "GridClient",
            },
            Param {
                name: "simulation",
                ty: "&mut SimulationState",
            },
            Param {
                name: "object_backup",
                ty: "&mut Option<LiveBackup>",
            },
            Param {
                name: "child_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "take_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "buy_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "appearance_save",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "terrain_save",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "notecard_store",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "cross_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "rez_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "script_rez_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "region_write_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "remote_load_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "notecard_drive",
                ty: "&mut Option<tokio::task::JoinHandle<()>>",
            },
            Param {
                name: "start_chat",
                ty: "&mut Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>",
            },
            Param {
                name: "http",
                ty: "&mut tokio::task::JoinHandle<std::io::Result<()>>",
            },
            Param {
                name: "stop_http",
                ty: "oneshot::Sender<()>",
            },
            Param {
                name: "metrics_task",
                ty: "&mut Option<tokio::task::JoinHandle<std::io::Result<()>>>",
            },
            Param {
                name: "stop_metrics",
                ty: "Option<oneshot::Sender<()>>",
            },
            Param {
                name: "remote_admin_task",
                ty: "&mut Option<tokio::task::JoinHandle<std::io::Result<()>>>",
            },
            Param {
                name: "stop_remote_admin",
                ty: "Option<oneshot::Sender<()>>",
            },
            Param {
                name: "outcome",
                ty: "Result<(), RunError>",
            },
            Param {
                name: "terrain_hold",
                ty: "Option<Arc<TerrainFrame>>",
            },
        ],
        outputs: &[],
    },
];

/// The startup child's path, beside `main.rs`.
const STARTUP_FILE: &str = "crates/ferroan-region/src/startup.rs";

/// Everything the split computed. Writing is the caller's, so nothing reaches
/// the tree until every line is known and proven.
struct Plan {
    main_out: String,
    children: Vec<(&'static str, String)>,
    report: Vec<String>,
}

fn split_usage(problem: &str) -> ExitCode {
    eprintln!("frame-split split-region: {problem}");
    eprintln!(
        "usage: cargo xtask frame-split split-region [--list] <startup|circuit_dispatch|scene_call|all>..."
    );
    ExitCode::from(2)
}

pub(crate) fn split_region(args: &[&str]) -> ExitCode {
    let mut list = false;
    let mut want: Vec<&str> = Vec::new();
    for arg in args {
        match *arg {
            "--list" => list = true,
            "all" => {
                for name in ["startup", "circuit_dispatch", "scene_call"] {
                    if !want.contains(&name) {
                        want.push(name);
                    }
                }
            }
            "startup" | "circuit_dispatch" | "scene_call" => {
                if !want.contains(arg) {
                    want.push(arg);
                }
            }
            other => return split_usage(&format!("unknown area {other}")),
        }
    }
    if !list && want.is_empty() {
        return split_usage(
            "split-region needs at least one area: startup, circuit_dispatch, scene_call or all",
        );
    }
    let root = repo_root();
    match compute_split_region(&root, &want, list) {
        Ok(plan) => {
            for line in &plan.report {
                println!("{line}");
            }
            if list {
                return ExitCode::SUCCESS;
            }
            // The formatter's edition is read before anything is written, so a
            // manifest this command cannot read fails the run with the tree
            // untouched.
            let edition = match workspace_edition(&root) {
                Ok(edition) => edition,
                Err(problem) => {
                    eprintln!("frame-split split-region: {problem}");
                    return ExitCode::FAILURE;
                }
            };
            let main_path = root.join(REGION_MAIN);
            // The pre-run image of every file this command is about to write,
            // so a formatter failure can put the tree back exactly as the run
            // found it. A child module the tree does not hold yet is recorded
            // as absent, which the restore removes again.
            let original_main = match std::fs::read_to_string(&main_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!(
                        "frame-split split-region: cannot read {} for the restore image: {error}",
                        main_path.display()
                    );
                    return ExitCode::FAILURE;
                }
            };
            let mut original_children: Vec<(&'static str, Option<String>)> = Vec::new();
            for &(path, _) in &plan.children {
                let target = root.join(path);
                match std::fs::read_to_string(&target) {
                    Ok(text) => original_children.push((path, Some(text))),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        original_children.push((path, None));
                    }
                    Err(error) => {
                        eprintln!(
                            "frame-split split-region: cannot read {} for the restore image: {error}",
                            target.display()
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            let rustfmt = env_rustfmt();
            write_and_format_region(
                &root,
                &main_path,
                &plan,
                &original_main,
                &original_children,
                &edition,
                &rustfmt,
            )
        }
        Err(text) => {
            eprintln!("frame-split split-region: {text}");
            ExitCode::FAILURE
        }
    }
}

fn env_rustfmt() -> std::path::PathBuf {
    std::env::var_os("RUSTFMT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("rustfmt"))
}

/// One `use` statement of the root's use block, as the cut text holds it.
struct UseStmt {
    /// 1-based inclusive line span.
    start: usize,
    end: usize,
    /// The path before the last segment: `ferroan_client` for a group,
    /// `ferroan_region::groups` for `use ferroan_region::groups::X;`.
    path: String,
    /// The names the statement binds.
    names: Vec<String>,
}

/// Every top-level item of the use block, in file order, and the region's
/// bounds. The block is the run of `use` statements and the blank lines
/// between them from the first `use ` line to the last statement.
fn parse_use_block(orig: &[&str]) -> Result<(usize, usize, Vec<UseStmt>), String> {
    let Some(first) = orig.iter().position(|l| l.starts_with("use ")) else {
        return Err(format!("{REGION_MAIN} holds no `use` block"));
    };
    let mut stmts: Vec<UseStmt> = Vec::new();
    let mut i = first;
    let mut last_end = first;
    while i < orig.len() {
        let line = orig[i];
        if line.is_empty() {
            i += 1;
            continue;
        }
        let Some(rest) = line.strip_prefix("use ") else {
            break;
        };
        if line.ends_with("::{") {
            let path = rest[..rest.len() - 3].to_string();
            let mut j = i + 1;
            let mut inner = String::new();
            while j < orig.len() && !orig[j].starts_with("};") {
                inner.push_str(orig[j].trim());
                j += 1;
            }
            if j >= orig.len() {
                return Err(format!(
                    "{}: the use group at line {} is not closed",
                    REGION_MAIN,
                    i + 1
                ));
            }
            stmts.push(UseStmt {
                start: i + 1,
                end: j + 1,
                path,
                names: split_names(&inner),
            });
            last_end = j;
            i = j + 1;
            continue;
        }
        if rest.ends_with("};") {
            let Some(open) = rest.find("::{") else {
                return Err(format!(
                    "{}: cannot read the use at line {}",
                    REGION_MAIN,
                    i + 1
                ));
            };
            let path = rest[..open].to_string();
            let inner = &rest[open + 3..rest.len() - 2];
            stmts.push(UseStmt {
                start: i + 1,
                end: i + 1,
                path,
                names: split_names(inner),
            });
            last_end = i;
            i += 1;
            continue;
        }
        if let Some(body) = rest.strip_suffix(';') {
            let Some(cut) = body.rfind("::") else {
                return Err(format!(
                    "{}: cannot read the use at line {}",
                    REGION_MAIN,
                    i + 1
                ));
            };
            stmts.push(UseStmt {
                start: i + 1,
                end: i + 1,
                path: body[..cut].to_string(),
                names: vec![body[cut + 2..].to_string()],
            });
            last_end = i;
            i += 1;
            continue;
        }
        break;
    }
    if stmts.is_empty() {
        return Err(format!("{REGION_MAIN}: no `use` statement parses"));
    }
    Ok((first + 1, last_end + 1, stmts))
}

fn split_names(inner: &str) -> Vec<String> {
    inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// One name the move touches: an item that left the root, or a name of the
/// root's use block. The counts decide what `main.rs` keeps and what each
/// child imports.
struct NameInfo {
    name: String,
    /// The module that owns the name after the move: an area name, or
    /// `startup`. `None` for a use-block name that names no moved item.
    owner: Option<&'static str>,
    /// The path to re-import a use-block name from, when it leaves the block.
    use_path: Option<String>,
    /// References in the cut text's production lines, outside the use block.
    root_prod: usize,
    /// References in the cut text's test lines, outside the use block.
    root_test: usize,
    /// References per child, in the children's order.
    child_use: Vec<usize>,
}

/// The cut text's per-line test marks: a line inside a top-level item whose
/// own header or attributes carry a `cfg` that reads `test`.
fn test_marks(orig: &[&str]) -> Result<Vec<bool>, String> {
    let scanned = scan(&orig.join("\n"))?;
    let nlines = orig.len();
    let mut is_test = vec![false; nlines + 2];
    for it in &scanned.items {
        if !it.path.is_empty() || !gated_test(orig, it) {
            continue;
        }
        let stop = it.end.min(nlines + 1);
        for slot in is_test.iter_mut().take(stop + 1).skip(it.start) {
            *slot = true;
        }
    }
    Ok(is_test)
}

/// Locate the one top-level `fn serve`.
fn locate_serve<'i>(top: &[&'i Item]) -> Result<&'i Item, String> {
    let hits: Vec<&&Item> = top
        .iter()
        .filter(|it| it.kind == "fn" && it.label == "serve")
        .collect();
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(
            "the `startup` area names a top-level `fn` `serve` this file does not hold: the \
             file is already split, or the row is stale"
                .to_string(),
        ),
        n => Err(format!(
            "the `startup` area's `fn serve` matches {n} top-level items; the split needs \
             exactly one"
        )),
    }
}

/// Cut `serve`'s body into the stages' segments: each stage's segment runs
/// from its anchor line to the line before the next stage's anchor, and the
/// last runs to the line before `serve`'s closing brace. The anchor is the
/// first occurrence of its exact line at or after the previous stage's
/// anchor, so a line that repeats inside an earlier stage cannot take it.
fn stage_segments(orig: &[&str], serve: &Item) -> Result<Vec<(usize, usize)>, String> {
    let mut from = serve.start + 1;
    let mut starts: Vec<usize> = Vec::new();
    for stage in STAGES.iter() {
        let found = (from..=serve.end - 1)
            .find(|&ln| orig[ln - 1] == stage.anchor)
            .ok_or_else(|| {
                format!(
                    "serve's body holds no line `{}` at or after line {from}: a stage anchor is \
                     stale, so the merge that moved it is this round's to re-point in \
                     xtask/src/region_split.rs",
                    stage.anchor.trim()
                )
            })?;
        starts.push(found);
        from = found + 1;
    }
    let mut segments: Vec<(usize, usize)> = Vec::new();
    for (i, &start) in starts.iter().enumerate() {
        let end = if i + 1 < starts.len() {
            starts[i + 1] - 1
        } else {
            serve.end - 1
        };
        if start > end {
            return Err(format!(
                "the stage `{}` holds no lines: its anchor is the line after the next stage's",
                STAGES[i].name
            ));
        }
        segments.push((start, end));
    }
    Ok(segments)
}

fn compute_split_region(root: &Path, want: &[&str], list: bool) -> Result<Plan, String> {
    let path = root.join(REGION_MAIN);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !text.ends_with('\n') {
        return Err(format!("{REGION_MAIN} does not end with a newline"));
    }
    let scanned = scan(&text)?;
    let orig: Vec<&str> = text.split('\n').collect();
    let nlines = orig.len() - 1;
    let top: Vec<&Item> = scanned
        .items
        .iter()
        .filter(|it| it.path.is_empty())
        .collect();

    // A file that already declares one of the wanted areas' modules is the
    // split image: this branch's own `main.rs` once the move has run, and
    // origin/main's once the move has landed. The command regenerates every
    // file from an unsplit base, and inserting the declarations a second time
    // would leave the earlier block behind, so refuse instead -- and name a
    // recovery that can run.
    for name in want {
        let decl = format!("mod {name};");
        if orig.contains(&decl.as_str()) {
            return Err(format!(
                "{REGION_MAIN} already declares `{decl}`, so this is the split image and holds \
                 none of the items left to cut: the command regenerates the child modules from \
                 an unsplit base, so restore the `main.rs` from before the declarations landed \
                 -- the merge base's, for instance -- and run `split-region all`, or edit the \
                 child modules directly."
            ));
        }
    }

    // ------------------------------------------------------------------
    // locate the areas' items
    // ------------------------------------------------------------------
    let mut placed: Vec<Placed> = Vec::new();
    for (ai, area) in AREAS.iter().enumerate() {
        if !want.contains(&area.name) {
            continue;
        }
        for (kind, label) in area.items {
            let hits: Vec<&&Item> = top
                .iter()
                .filter(|it| it.kind == *kind && it.label == *label)
                .collect();
            match hits.len() {
                1 => placed.push(Placed {
                    area: ai,
                    kind,
                    label: (*label).to_string(),
                    start: hits[0].start,
                    end: hits[0].end,
                }),
                0 => {
                    return Err(format!(
                        "the `{}` area names a top-level `{kind}` `{label}` this file does not \
                         hold: the file is already split, or the area's row is stale. \
                         `split-region --list` prints every top-level item.",
                        area.name
                    ));
                }
                n => {
                    return Err(format!(
                        "the `{}` area's `{kind}` `{label}` matches {n} top-level items; the \
                         split needs exactly one",
                        area.name
                    ));
                }
            }
        }
    }
    placed.sort_by_key(|p| p.start);
    for pair in placed.windows(2) {
        if pair[1].start <= pair[0].end {
            return Err(format!(
                "moved ranges overlap: {}-{} and {}-{}",
                pair[0].start, pair[0].end, pair[1].start, pair[1].end
            ));
        }
    }

    // ------------------------------------------------------------------
    // locate `serve` and cut its body into the stages' segments
    // ------------------------------------------------------------------
    let startup_wanted = want.contains(&"startup");
    let serve = if startup_wanted {
        Some(locate_serve(&top)?)
    } else {
        None
    };
    let segments = match serve {
        Some(s) => stage_segments(&orig, s)?,
        None => Vec::new(),
    };

    if list {
        let mut report = vec![format!(
            "the {} top-level items of {REGION_MAIN}:",
            top.len()
        )];
        for it in &top {
            report.push(format!(
                "{:>6}-{:<6} {:<6} {} ({} lines)",
                it.start,
                it.end,
                it.kind,
                it.label,
                it.end - it.start + 1
            ));
        }
        if let Some(s) = serve {
            report.push(format!(
                "`serve` is {}-{}; its body's stage anchors land at:",
                s.start, s.end
            ));
            for (stage, (start, end)) in STAGES.iter().zip(segments.iter()) {
                report.push(format!(
                    "  {:<16} {:>6}-{:>6}  anchor: {}",
                    stage.name,
                    start,
                    end,
                    stage.anchor.trim()
                ));
            }
        }
        return Ok(Plan {
            main_out: String::new(),
            children: Vec::new(),
            report,
        });
    }

    // ------------------------------------------------------------------
    // the children: the areas' moved items, then `serve`'s stages
    // ------------------------------------------------------------------
    // One child per entry, in the order the counts index them: the wanted
    // areas, then `startup`.
    let mut child_module: Vec<&'static str> = Vec::new();
    let mut child_file: Vec<&'static str> = Vec::new();
    let mut child_body: Vec<String> = Vec::new();
    let mut moved_lines = 0usize;
    let mut widened = 0usize;
    let mut proven = 0usize;
    for (ai, area) in AREAS.iter().enumerate() {
        if !want.contains(&area.name) {
            continue;
        }
        let mine: Vec<&Placed> = placed.iter().filter(|p| p.area == ai).collect();
        let mut body = String::new();
        let mut area_lines = 0usize;
        let mut area_widened = 0usize;
        for (i, p) in mine.iter().enumerate() {
            if i > 0 {
                body.push('\n');
            }
            let (block, n, ok) = moved_and_widened(&orig, p)?;
            if !ok {
                return Err(format!(
                    "the {}-{} item changed by more than the inserted `{WIDEN}`",
                    p.start, p.end
                ));
            }
            area_lines += p.end - p.start + 1;
            area_widened += n;
            proven += 1;
            for line in &block {
                body.push_str(line);
                body.push('\n');
            }
        }
        moved_lines += area_lines;
        widened += area_widened;
        child_module.push(area.name);
        child_file.push(area.file);
        child_body.push(body);
    }
    let mut stage_bodies: Vec<String> = Vec::new();
    let mut body_strips: Vec<(&'static str, &'static str)> = Vec::new();
    if serve.is_some() {
        let mut body = driver_text(&segments);
        for (stage, (start, end)) in STAGES.iter().zip(segments.iter()) {
            body.push('\n');
            let lines: Vec<String> = (*start..=*end).map(|ln| orig[ln - 1].to_string()).collect();
            moved_lines += end - start + 1;
            let (lines, drops) = strip_body_muts(&lines, stage.outputs);
            for name in drops {
                body_strips.push((stage.name, name));
            }
            body.push_str(&stage_fn_text(stage, &lines));
            stage_bodies.push(format!("{} ({}-{})", stage.name, start, end));
        }
        child_module.push("startup");
        child_file.push(STARTUP_FILE);
        child_body.push(body);
    }

    // ------------------------------------------------------------------
    // the root's own file: the moved runs and `serve` out, each with the
    // blank line the cut leaves behind
    // ------------------------------------------------------------------
    let mut drop_line = vec![false; nlines + 2];
    let mut drops: Vec<(usize, usize)> = placed.iter().map(|p| (p.start, p.end)).collect();
    if let Some(s) = serve {
        drops.push((s.start, s.end));
    }
    for (start, end) in drops {
        let stop = end.min(nlines + 1);
        for slot in drop_line.iter_mut().take(stop + 1).skip(start) {
            *slot = true;
        }
        // The blank line the cut leaves behind goes with the run, so two
        // neighbours keep the one blank between them.
        let after = end + 1;
        if after <= nlines && orig[after - 1].trim().is_empty() {
            drop_line[after] = true;
        }
    }
    let mut cut_lines: Vec<String> = Vec::new();
    for ln in 1..=nlines {
        if drop_line[ln] {
            continue;
        }
        cut_lines.push(orig[ln - 1].to_string());
    }
    let dropped: usize = drop_line.iter().filter(|&&d| d).count();

    // The two source-text tests that pin `serve`'s statements read the file
    // the statements moved to, through the one replacement. Any other count
    // is a test the merge rewrote, and the round's to re-point, not the
    // command's to guess.
    let old_block: Vec<&str> = TEST_REPLACEMENT_OLD.lines().collect();
    let new_text = test_replacement_new();
    let new_block: Vec<&str> = new_text.lines().collect();
    let replaced = replace_block(&mut cut_lines, &old_block, &new_block);
    if replaced != 2 {
        return Err(format!(
            "the source-text slice the two `serve` tests take appears {replaced} times in the \
             cut text; the command replaces exactly the two it knows, so a test the merge \
             rewrote is the round's to re-point in xtask/src/region_split.rs"
        ));
    }

    // ------------------------------------------------------------------
    // who reads each name: the root's production code, the root's test
    // module, and each child
    // ------------------------------------------------------------------
    let cut_text = format!("{}\n", cut_lines.join("\n"));
    let cut_refs: Vec<&str> = cut_lines.iter().map(String::as_str).collect();
    let is_test = test_marks(&cut_refs)?;
    let (use_first, use_last, stmts) = parse_use_block(&cut_refs)?;
    let root_code = neutralised_lines(&cut_text)?;

    // The names the move takes out of the root: every moved item's label and
    // `serve` itself. A name that is also a use-block name would need two
    // decisions at once, and none of this file's is, so refuse instead.
    let mut names: Vec<NameInfo> = Vec::new();
    let owner_of = |name: &str| -> Option<&'static str> {
        for p in &placed {
            if p.label == name {
                return Some(AREAS[p.area].name);
            }
        }
        if name == "serve" {
            return Some("startup");
        }
        None
    };
    for p in &placed {
        if matches!(p.kind, "type" | "fn" | "const" | "macro") {
            names.push(NameInfo {
                name: p.label.clone(),
                owner: owner_of(&p.label),
                use_path: None,
                root_prod: 0,
                root_test: 0,
                child_use: vec![0; child_body.len()],
            });
        }
    }
    if serve.is_some() {
        names.push(NameInfo {
            name: "serve".to_string(),
            owner: Some("startup"),
            use_path: None,
            root_prod: 0,
            root_test: 0,
            child_use: vec![0; child_body.len()],
        });
    }
    names.sort_by(|a, b| a.name.cmp(&b.name));
    names.dedup_by(|a, b| a.name == b.name);
    for info in &mut names {
        if let Some(stmt) = stmts.iter().find(|s| s.names.contains(&info.name)) {
            return Err(format!(
                "`{}` is both a moved item and a name of the use block ({}), so the move cannot \
                 decide one thing for it",
                info.name, stmt.path
            ));
        }
    }

    // The use block's own names, each with the path to re-import it from.
    let mut use_names: Vec<(String, String)> = Vec::new();
    for stmt in &stmts {
        for name in &stmt.names {
            use_names.push((name.clone(), stmt.path.clone()));
        }
    }
    use_names.sort();
    use_names.dedup();

    // Count every name over the cut text's production and test lines outside
    // the use block, and over each child's text.
    let child_code: Vec<Vec<String>> = child_body
        .iter()
        .map(|b| neutralised_lines(b))
        .collect::<Result<Vec<_>, _>>()?;
    for (name, _) in &use_names {
        names.push(NameInfo {
            name: name.clone(),
            owner: None,
            use_path: use_names
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, p)| p.clone()),
            root_prod: 0,
            root_test: 0,
            child_use: vec![0; child_body.len()],
        });
    }
    for ln in 1..=cut_refs.len() {
        if (use_first..=use_last).contains(&ln) {
            continue;
        }
        let line = &root_code[ln - 1];
        for info in &mut names {
            let c = count_refs(line, &info.name);
            if c == 0 {
                continue;
            }
            if is_test[ln] {
                info.root_test += c;
            } else {
                info.root_prod += c;
            }
        }
    }
    for (ci, lines) in child_code.iter().enumerate() {
        for info in &mut names {
            info.child_use[ci] = lines.iter().map(|l| count_refs(l, &info.name)).sum();
        }
    }

    // ------------------------------------------------------------------
    // the decisions: what the use block keeps and gates, what each child
    // imports, and the rebindings `main.rs` gets
    // ------------------------------------------------------------------
    let mut gated_imports: Vec<(String, String)> = Vec::new();
    let mut rebinds: Vec<(String, String, bool)> = Vec::new();
    let mut pruned_names: Vec<String> = Vec::new();
    let mut child_imports: Vec<Vec<String>> = vec![Vec::new(); child_body.len()];
    for info in &names {
        match &info.owner {
            Some(owner) => {
                let owner = (*owner).to_string();
                if info.root_prod > 0 {
                    rebinds.push((owner.clone(), info.name.clone(), false));
                } else if info.root_test > 0 {
                    rebinds.push((owner.clone(), info.name.clone(), true));
                }
                // A child that reaches the name and cannot through a plain
                // root binding imports it from its own module: a gated
                // root binding is not there in a production build, and an
                // absent one is there nowhere.
                if info.root_prod == 0 {
                    for ci in 0..child_body.len() {
                        if info.child_use[ci] > 0 && child_module[ci] != owner {
                            child_imports[ci].push(format!("use super::{}::{};", owner, info.name));
                        }
                    }
                }
            }
            None => {
                let use_path = info.use_path.clone().unwrap_or_default();
                if info.root_prod == 0 {
                    if info.root_test > 0 {
                        gated_imports.push((use_path.clone(), info.name.clone()));
                    } else {
                        pruned_names.push(info.name.clone());
                    }
                    for ci in 0..child_body.len() {
                        if info.child_use[ci] > 0 {
                            child_imports[ci].push(format!("use {}::{};", use_path, info.name));
                        }
                    }
                }
            }
        }
    }
    pruned_names.sort();
    gated_imports.sort();

    // The use statements the pruning changes, as replacement lines: `None`
    // keeps the statement as the file holds it, an empty vector removes it.
    let replacements: Vec<(usize, usize, Option<Vec<String>>)> = stmts
        .iter()
        .map(|s| {
            let kept: Vec<String> = s
                .names
                .iter()
                .filter(|n| {
                    !names
                        .iter()
                        .any(|info| info.owner.is_none() && info.root_prod == 0 && info.name == **n)
                })
                .cloned()
                .collect();
            let replacement = if kept.len() == s.names.len() {
                None
            } else if kept.is_empty() {
                Some(Vec::new())
            } else if kept.len() == 1 {
                Some(vec![format!("use {}::{};", s.path, kept[0])])
            } else {
                Some(vec![format!("use {}::{{{}}};", s.path, kept.join(", "))])
            };
            (s.start, s.end, replacement)
        })
        .collect();

    // The anchor must be there exactly once: the declarations go after it.
    let anchor_hits = cut_lines.iter().filter(|l| **l == DECL_ANCHOR).count();
    if anchor_hits != 1 {
        return Err(format!(
            "the cut text holds `{DECL_ANCHOR}` {anchor_hits} times; the declarations go after \
             the one line"
        ));
    }
    let mut decl_block: Vec<String> = vec![String::new()];
    if !gated_imports.is_empty() {
        for (use_path, name) in &gated_imports {
            decl_block.push("#[cfg(test)]".to_string());
            decl_block.push(format!("use {}::{};", use_path, name));
        }
        decl_block.push(String::new());
    }
    for line in DECL_DOC {
        decl_block.push((*line).to_string());
    }
    let mut mods: Vec<&'static str> = AREAS
        .iter()
        .filter(|a| want.contains(&a.name))
        .map(|a| a.name)
        .collect();
    if startup_wanted {
        mods.push("startup");
    }
    mods.sort_unstable();
    for name in &mods {
        decl_block.push(format!("mod {name};"));
    }
    decl_block.push(String::new());
    rebinds.sort();
    for (module, name, gated) in &rebinds {
        if *gated {
            decl_block.push("#[cfg(test)]".to_string());
        }
        decl_block.push(format!("use {}::{};", module, name));
    }

    let mut main_out_lines: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < cut_lines.len() {
        let is_anchor = cut_lines[i] == DECL_ANCHOR;
        match stmts.iter().find(|s| s.start == i + 1) {
            None => {
                main_out_lines.push(cut_lines[i].clone());
                i += 1;
            }
            Some(s) => {
                let replacement = replacements
                    .iter()
                    .find(|(start, _, _)| *start == s.start)
                    .and_then(|(_, _, r)| r.clone());
                match replacement {
                    None => main_out_lines.extend(cut_lines[i..s.end].iter().cloned()),
                    Some(lines) => main_out_lines.extend(lines),
                }
                i = s.end;
            }
        }
        if is_anchor {
            main_out_lines.extend(decl_block.iter().cloned());
        }
    }
    let main_out = format!("{}\n", main_out_lines.join("\n"));

    // ------------------------------------------------------------------
    // the children's files: the header, the doc, the imports the counts
    // decided, the glob, and the moved text
    // ------------------------------------------------------------------
    let mut children: Vec<(&'static str, String)> = Vec::new();
    for ci in 0..child_body.len() {
        let doc = if child_module[ci] == "startup" {
            STARTUP_DOC
        } else {
            AREAS
                .iter()
                .find(|a| a.name == child_module[ci])
                .map(|a| a.doc)
                .unwrap_or(&[])
        };
        let mut out = String::new();
        out.push_str("// Copyright (c) 2026 Ferroan contributors\n");
        out.push_str("// SPDX-License-Identifier: MIT\n");
        out.push('\n');
        for line in doc {
            if line.is_empty() {
                out.push_str("//!\n");
            } else {
                out.push_str("//! ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push('\n');
        let mut imports = child_imports[ci].clone();
        imports.sort();
        imports.dedup();
        for import in &imports {
            out.push_str(import);
            out.push('\n');
        }
        out.push_str("use super::*;\n");
        out.push('\n');
        out.push_str(&child_body[ci]);
        children.push((child_file[ci], out));
    }

    // ------------------------------------------------------------------
    // the report
    // ------------------------------------------------------------------
    let mut report: Vec<String> = Vec::new();
    for (ai, area) in AREAS.iter().enumerate() {
        if !want.contains(&area.name) {
            continue;
        }
        let mine: Vec<&Placed> = placed.iter().filter(|p| p.area == ai).collect();
        let lines: usize = mine.iter().map(|p| p.end - p.start + 1).sum();
        report.push(format!(
            "  {}: {} items, {} lines moved",
            area.name,
            mine.len(),
            lines
        ));
    }
    if let Some(s) = serve {
        report.push(format!(
            "  startup: serve's {}-{} ({} lines) cut into {} stages: {}",
            s.start,
            s.end,
            s.end - s.start + 1,
            STAGES.len(),
            stage_bodies.join(", ")
        ));
    }
    if !body_strips.is_empty() {
        let listed: Vec<String> = body_strips
            .iter()
            .map(|(stage, name)| format!("{name} in {stage}"))
            .collect();
        report.push(format!(
            "  startup: {} stage-body declaration{} lost {}, the mutable use having moved to a later stage: {}",
            listed.len(),
            if listed.len() == 1 { "" } else { "s" },
            if listed.len() == 1 { "its" } else { "their" },
            listed.join(", ")
        ));
    }
    report.push(format!(
        "  {REGION_MAIN}: {moved_lines} lines moved out, {} dropped with them, {widened} lines \
         widened across {proven} items, {} bindings ({} gated), {} use-block names pruned ({} of \
         them gated), the source-text slice replaced in 2 tests",
        dropped - moved_lines,
        rebinds.len(),
        rebinds.iter().filter(|r| r.2).count(),
        pruned_names.len() + gated_imports.len(),
        gated_imports.len()
    ));
    for (module, name, gated) in &rebinds {
        report.push(format!(
            "  binding{}: use {}::{};",
            if *gated { " (test only)" } else { "" },
            module,
            name
        ));
    }
    for (use_path, name) in &gated_imports {
        report.push(format!(
            "  gated in the use block: use {}::{};",
            use_path, name
        ));
    }
    for name in &pruned_names {
        report.push(format!("  pruned from the use block: {name}"));
    }
    for ci in 0..child_body.len() {
        for import in &child_imports[ci] {
            report.push(format!("  import in {}: {import}", child_module[ci]));
        }
    }
    Ok(Plan {
        main_out,
        children,
        report,
    })
}

/// Replace the first occurrence of `old` with `new` in `lines` and return
/// how many occurrences the text held, replaced or not: the caller decides
/// the count it needs.
fn replace_block(lines: &mut Vec<String>, old: &[&str], new: &[&str]) -> usize {
    let mut found = 0usize;
    let mut i = 0usize;
    while i < lines.len() {
        let matches = (0..old.len()).all(|k| lines.get(i + k).map(String::as_str) == Some(old[k]));
        if matches {
            found += 1;
            lines.drain(i..i + old.len());
            for (k, line) in new.iter().enumerate() {
                lines.insert(i + k, (*line).to_string());
            }
            i += new.len();
        } else {
            i += 1;
        }
    }
    found
}

/// The argument expression a driver passes for one parameter, read off the
/// declared type.
fn driver_arg(p: &Param) -> String {
    if p.ty.starts_with("&mut ") {
        format!("&mut {}", p.name)
    } else if p.ty.starts_with('&') {
        format!("&{}", p.name)
    } else {
        p.name.to_string()
    }
}

/// Is the driver's binding for `name`, made under stage `i`, `mut`? A
/// binding is mutable when a later stage takes the name by mutable
/// reference before any earlier stage moves it by value: a shared
/// reference leaves the binding alive, a by-value argument ends it, and
/// what flows on is the stage's return, bound anew under its own call.
fn binding_mutable(name: &str, i: usize) -> bool {
    let mut mutable = false;
    'bindings: for s in &STAGES[i + 1..] {
        for p in s.params {
            if p.name != name {
                continue;
            }
            if p.ty.starts_with("&mut ") {
                mutable = true;
                break 'bindings;
            }
            if !p.ty.starts_with('&') {
                // Taken by value: the binding moves into that call and dies
                // here.
                break 'bindings;
            }
            // A shared reference leaves the binding alive.
        }
    }
    mutable
}

/// The driver: `serve`'s signature, the stages' calls in order, and the
/// bindings their returns land in, each binding's `mut` being
/// `binding_mutable`'s call on the name and the stage under it.
fn driver_text(segments: &[(usize, usize)]) -> String {
    let _ = segments;
    let mut out = String::new();
    out.push_str("pub(super) async fn serve(mut config: RegionConfig) -> Result<(), RunError> {\n");
    for (i, stage) in STAGES.iter().enumerate() {
        let args: Vec<String> = stage.params.iter().map(driver_arg).collect();
        let call = format!("{}({}).await", stage.name, args.join(", "));
        if stage.outputs.is_empty() {
            out.push_str(&format!("    {call}\n"));
            continue;
        }
        let binds: Vec<String> = stage
            .outputs
            .iter()
            .map(|(name, _)| {
                if binding_mutable(name, i) {
                    format!("mut {name}")
                } else {
                    (*name).to_string()
                }
            })
            .collect();
        if stage.outputs.len() == 1 {
            out.push_str(&format!("    let {} = {call}?;\n", binds[0]));
        } else {
            out.push_str(&format!("    let ({}) = {call}?;\n", binds.join(", ")));
        }
    }
    out.push_str("}\n");
    out
}

/// Count the whole-word occurrences of `name` across the stage's body.
fn word_count(lines: &[String], name: &str) -> usize {
    let mut count = 0;
    for line in lines {
        let lb = line.as_bytes();
        let mut at = 0;
        while let Some(found) = line[at..].find(name) {
            let start = at + found;
            let end = start + name.len();
            let before_ok =
                start == 0 || !(lb[start - 1].is_ascii_alphanumeric() || lb[start - 1] == b'_');
            let after_ok = end == lb.len() || !(lb[end].is_ascii_alphanumeric() || lb[end] == b'_');
            if before_ok && after_ok {
                count += 1;
            }
            at = start + 1;
        }
    }
    count
}

/// Drop the `mut` a stage body's declaration carries for a use the split
/// moved to a later stage: `serve` held `let mut object_backup` because the
/// backup's finish took it by mutable reference two stages on, and in the
/// stage that declares it the keyword is now unused. Both declaration shapes
/// are in scope, the `let mut NAME` and the `mut NAME` inside a
/// `let (first, mut second)` destructuring pattern. The drop happens only
/// where the body mentions the name exactly once, the declaration itself,
/// so nothing the stage still does can need the mutability; a name mentioned
/// anywhere else keeps its `mut`, and what the scan cannot see, the compiler
/// has the last word on. Each dropped keyword is reported by name.
fn strip_body_muts(
    lines: &[String],
    outputs: &[(&'static str, &'static str)],
) -> (Vec<String>, Vec<&'static str>) {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut dropped: Vec<&'static str> = Vec::new();
    for line in lines {
        let mut rendered = line.clone();
        for (name, _) in outputs {
            if word_count(lines, name) != 1 {
                continue;
            }
            let decl = format!("let mut {name}");
            if let Some(at) = rendered.find(&decl) {
                let after = at + decl.len();
                let continues = rendered[after..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
                if continues {
                    continue;
                }
                rendered.replace_range(at..after, &format!("let {name}"));
                dropped.push(name);
                continue;
            }
            // The destructuring shape. A `&mut` before the name is a mutable
            // borrow expression, not a pattern, so it is left alone.
            if !rendered.contains("let (") {
                continue;
            }
            let pat = format!("mut {name}");
            let mut at = 0;
            let mut found: Option<(usize, usize)> = None;
            while let Some(hit) = rendered[at..].find(&pat) {
                let start = at + hit;
                let before = rendered[..start].chars().next_back();
                let after = start + pat.len();
                let continues = rendered[after..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
                at = start + 1;
                if before == Some('&') || continues {
                    continue;
                }
                found = Some((start, after));
                break;
            }
            if let Some((start, after)) = found {
                rendered.replace_range(start..after, name);
                dropped.push(name);
            }
        }
        out.push(rendered);
    }
    (out, dropped)
}

/// One stage function: its doc, the too-many-arguments allow when the
/// declaration is wide, the needless-borrow allow every stage carries
/// because the frozen lines borrow names `serve` held owned and the stage
/// takes them as references, the signature the declarations fix, the
/// segment's lines byte for byte, and the tail that returns what the stage
/// makes. The last stage's segment ends in the expression `serve` ended in,
/// and takes no tail.
fn stage_fn_text(stage: &Stage, lines: &[String]) -> String {
    let mut out = String::new();
    for line in stage.doc {
        out.push_str("/// ");
        out.push_str(line);
        out.push('\n');
    }
    if stage.params.len() > 7 {
        out.push_str("#[allow(clippy::too_many_arguments)]\n");
    }
    out.push_str("#[allow(clippy::needless_borrow)]\n");
    let params: Vec<String> = stage
        .params
        .iter()
        .map(|p| {
            if stage.mut_params.contains(&p.name) {
                format!("mut {}: {}", p.name, p.ty)
            } else {
                format!("{}: {}", p.name, p.ty)
            }
        })
        .collect();
    let ret = if stage.outputs.is_empty() {
        "Result<(), RunError>".to_string()
    } else if stage.outputs.len() == 1 {
        format!("Result<{}, RunError>", stage.outputs[0].1)
    } else {
        let tys: Vec<&str> = stage.outputs.iter().map(|o| o.1).collect();
        format!("Result<({}), RunError>", tys.join(", "))
    };
    out.push_str(&format!(
        "async fn {}({}) -> {} {{\n",
        stage.name,
        params.join(", "),
        ret
    ));
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    if !stage.outputs.is_empty() {
        let names: Vec<&str> = stage.outputs.iter().map(|o| o.0).collect();
        if names.len() == 1 {
            out.push_str(&format!("    Ok({})\n", names[0]));
        } else {
            out.push_str(&format!("    Ok(({}))\n", names.join(", ")));
        }
    }
    out.push_str("}\n");
    out
}

/// Put every file the run wrote back exactly as the run found it, so a
/// failed formatter does not leave a half-split tree that the command's own
/// refusal will not accept on the next run. A child module the run created
/// and the tree did not hold before is removed again. The returned list
/// names every file the restore itself could not write or remove.
fn restore_region(
    root: &Path,
    main_path: &Path,
    original_main: &str,
    children: &[(&'static str, Option<String>)],
) -> Vec<String> {
    let mut failures = Vec::new();
    if let Err(error) = std::fs::write(main_path, original_main) {
        failures.push(format!("{}: {error}", main_path.display()));
    }
    for (path, before) in children {
        let target = root.join(path);
        let result = match before {
            Some(text) => std::fs::write(&target, text),
            None => match std::fs::remove_file(&target) {
                Ok(()) => Ok(()),
                // The run never created it, so there is nothing to remove.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            },
        };
        if let Err(error) = result {
            failures.push(format!("{path}: {error}"));
        }
    }
    failures
}

/// Write the plan's files, format what was written and nothing else, and
/// report what the formatter re-wrote. Every failure after the pre-run
/// images are captured folds into the one `problem` and restores the tree,
/// so the restore wiring is a single path.
fn write_and_format_region(
    root: &Path,
    main_path: &Path,
    plan: &Plan,
    original_main: &str,
    original_children: &[(&'static str, Option<String>)],
    edition: &str,
    rustfmt: &Path,
) -> ExitCode {
    let mut problem: Option<String> = None;
    if let Err(error) = std::fs::write(main_path, &plan.main_out) {
        problem = Some(format!("cannot write {}: {error}", main_path.display()));
    }
    if problem.is_none() {
        for (path, text) in &plan.children {
            if let Err(error) = std::fs::write(root.join(path), text) {
                problem = Some(format!("cannot write {path}: {error}"));
                break;
            }
        }
    }
    let mut written: Vec<(String, String)> = Vec::new();
    if problem.is_none() {
        println!(
            "wrote {} and {}",
            main_path.display(),
            plan.children
                .iter()
                .map(|(p, _)| *p)
                .collect::<Vec<_>>()
                .join(", ")
        );
        // Then the formatter, over the files this command wrote and no
        // others, with `skip_children` so it does not follow a `mod`
        // declaration into a child it did not write, and the workspace
        // edition read from the root manifest.
        written.push((
            REGION_MAIN.to_string(),
            std::fs::read_to_string(main_path).unwrap_or_default(),
        ));
        for (path, _) in &plan.children {
            written.push((
                (*path).to_string(),
                std::fs::read_to_string(root.join(path)).unwrap_or_default(),
            ));
        }
        let status = Command::new(rustfmt)
            .arg("--edition")
            .arg(edition)
            .arg("--config")
            .arg("skip_children=true")
            .args(written.iter().map(|(path, _)| path.as_str()))
            .current_dir(root)
            .status();
        match status {
            Ok(status) if status.success() => {}
            Ok(status) => problem = Some(format!("rustfmt exited with {status}")),
            Err(error) => problem = Some(format!("could not run rustfmt: {error}")),
        }
    }
    if let Some(problem) = problem {
        eprintln!("frame-split split-region: {problem}");
        let failures = restore_region(root, main_path, original_main, original_children);
        if failures.is_empty() {
            eprintln!("frame-split split-region: every file is back as the run found it");
        } else {
            eprintln!("frame-split split-region: the restore failed for:");
            for failure in &failures {
                eprintln!("  {failure}");
            }
        }
        return ExitCode::FAILURE;
    }
    let mut changed = 0usize;
    for (path, before) in &written {
        let after = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        // A multiset difference, not a positional one: the formatter
        // splits a line into two, which moves every line below it and
        // would read as a change to all of them.
        let mut want: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in after.lines() {
            *want.entry(line).or_default() += 1;
        }
        let mut diffs = 0usize;
        for line in before.lines() {
            match want.get_mut(line) {
                Some(0) | None => diffs += 1,
                Some(n) => *n -= 1,
            }
        }
        if diffs > 0 {
            println!("  rustfmt re-wrote {diffs} line(s) of {path}");
            changed += diffs;
        }
    }
    println!("rustfmt changed {changed} line(s) in total");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_count_reads_whole_words_only() {
        let lines: Vec<String> = [
            "let mut object_backup = start(terrain);",
            "// object_backup stays; object_backupx does not",
            "finish(&mut object_backup);",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(word_count(&lines, "object_backup"), 3);
        assert_eq!(word_count(&lines, "object_backupx"), 1);
        assert_eq!(word_count(&lines, "shutdown"), 0);
    }

    #[test]
    fn strip_drops_the_mut_only_where_the_body_never_uses_it() {
        let lines: Vec<String> = [
            "    let mut object_backup = start(terrain);",
            "    let (stop_metrics, mut metrics_task) = build();",
            "    let mut shutdown = spawn();",
            "    let mut region_write_drive = None;",
            "    region_write_drive = Some(worker());",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let outputs = [
            ("object_backup", "Option<LiveBackup>"),
            ("metrics_task", "Option<JoinHandle<()>>"),
            ("shutdown", "JoinHandle<()>"),
            ("region_write_drive", "Option<JoinHandle<()>>"),
        ];
        let (out, dropped) = strip_body_muts(&lines, &outputs);
        assert_eq!(
            out,
            vec![
                "    let object_backup = start(terrain);",
                "    let (stop_metrics, metrics_task) = build();",
                "    let shutdown = spawn();",
                "    let mut region_write_drive = None;",
                "    region_write_drive = Some(worker());",
            ]
        );
        assert_eq!(dropped, vec!["object_backup", "metrics_task", "shutdown"]);
    }

    #[test]
    fn driver_arg_reads_the_borrow_off_the_type() {
        let p = Param {
            name: "config",
            ty: "&mut RegionConfig",
        };
        assert_eq!(driver_arg(&p), "&mut config");
        let p = Param {
            name: "terrain",
            ty: "&Option<Arc<TerrainFrame>>",
        };
        assert_eq!(driver_arg(&p), "&terrain");
        let p = Param {
            name: "grid",
            ty: "GridClient",
        };
        assert_eq!(driver_arg(&p), "grid");
    }

    #[test]
    fn the_driver_binding_is_mut_only_until_a_move_ends_it() {
        // Stage indices: workers 4, estate 5, http 6, register 7,
        // circuits 8, shutdown 9.
        // region_write_drive: estate takes it by value, so the workers
        // binding is moved and not mutable; the estate return is mutable
        // because register takes it by mutable reference.
        assert!(!binding_mutable("region_write_drive", 4));
        assert!(binding_mutable("region_write_drive", 5));
        // object_backup: workers takes it shared, register by &mut.
        assert!(binding_mutable("object_backup", 1));
        // stop_http: http makes it, register takes it by value.
        assert!(!binding_mutable("stop_http", 6));
        // http: register takes it by mutable reference.
        assert!(binding_mutable("http", 6));
        // circuit: listeners makes it, workers takes it shared, circuits
        // takes it by value, and no stage takes it by &mut.
        assert!(!binding_mutable("circuit", 2));
    }

    #[test]
    fn the_replacement_names_every_stage_once() {
        let text = test_replacement_new();
        for stage in STAGES.iter() {
            assert_eq!(
                text.matches(&format!("\"{}\"", stage.name)).count(),
                1,
                "{}: the replacement names it other than once",
                stage.name
            );
        }
        assert!(text.contains("include_str!(\"startup.rs\")"));
        assert!(text.contains("calls.sort();"));
        assert!(text.contains("let mut body = String::new();"));
    }

    #[test]
    fn the_stage_table_is_self_consistent() {
        for (i, stage) in STAGES.iter().enumerate() {
            for m in stage.mut_params {
                assert!(
                    stage.params.iter().any(|p| p.name == *m),
                    "{}: mut_params names no argument",
                    stage.name
                );
            }
            let mut names: Vec<&str> = stage.params.iter().map(|p| p.name).collect();
            let n = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), n, "{}: an argument is named twice", stage.name);
            let mut outs: Vec<&str> = stage.outputs.iter().map(|o| o.0).collect();
            let m = outs.len();
            outs.sort_unstable();
            outs.dedup();
            assert_eq!(outs.len(), m, "{}: a return is named twice", stage.name);
            if i + 1 < STAGES.len() {
                assert!(
                    !stage.outputs.is_empty(),
                    "{}: returns nothing before the last stage",
                    stage.name
                );
            }
        }
        assert!(STAGES[STAGES.len() - 1].outputs.is_empty());
    }

    #[test]
    fn the_region_restore_puts_every_file_back_as_the_run_found_it() {
        let dir = std::env::temp_dir().join(format!("q795d-region-restore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("crates").join("ferroan-region").join("src");
        std::fs::create_dir_all(&src).expect("the fixture tree");
        let main_path = src.join("main.rs");
        std::fs::write(&main_path, "the original main\n").expect("the fixture main");
        std::fs::write(src.join("circuit_dispatch.rs"), "the stale child\n")
            .expect("the fixture child");
        // The run overwrote the main and the stale child, and created one
        // the tree did not hold.
        std::fs::write(&main_path, "the split main\n").expect("the fixture main");
        std::fs::write(src.join("circuit_dispatch.rs"), "the split child\n")
            .expect("the fixture child");
        std::fs::write(src.join("startup.rs"), "the new child\n").expect("the fixture child");
        let children = [
            (
                "crates/ferroan-region/src/circuit_dispatch.rs",
                Some("the stale child\n".to_string()),
            ),
            ("crates/ferroan-region/src/startup.rs", None),
            // A child the run never created and the tree never held: the
            // restore has nothing to remove, and its absence is not a failure.
            ("crates/ferroan-region/src/scene_call.rs", None),
        ];
        let failures = restore_region(&dir, &main_path, "the original main\n", &children);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(
            std::fs::read_to_string(&main_path).expect("the fixture main"),
            "the original main\n",
            "the main is back as the run found it"
        );
        assert_eq!(
            std::fs::read_to_string(src.join("circuit_dispatch.rs")).expect("the fixture child"),
            "the stale child\n",
            "the stale child is back as the run found it"
        );
        assert!(
            !src.join("startup.rs").exists(),
            "the child the run created is removed again"
        );
        assert!(
            !src.join("scene_call.rs").exists(),
            "the child the run never created is untouched"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_failed_region_formatter_puts_the_tree_back_through_the_write_path() {
        // The region command's write, format and restore path is the frame
        // command's own machinery copied, which is exactly how a divergence
        // in `restore_region` would go unnoticed: this drives it end to end,
        // the way the frame side's twin test drives `write_and_format`. Every
        // failure after the pre-run images are captured folds into the one
        // `restore_region` call, and a formatter that is missing is the
        // failure every platform can force without a script. The plan is
        // hand-built: what this test pins is the failure path's wiring, and
        // the plan's own computation is proved by the re-run the record
        // carries, not here.
        let dir =
            std::env::temp_dir().join(format!("q795d-region-fmt-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("crates").join("ferroan-region").join("src");
        std::fs::create_dir_all(&src).expect("the fixture tree");
        let main_path = src.join("main.rs");
        std::fs::write(&main_path, "the unsplit main\n").expect("the fixture main");
        // A stale child for one of the plan's children, so the restore's
        // overwrite-back branch is exercised beside the remove branch; the
        // two children the tree does not hold come back as absent.
        std::fs::write(src.join("circuit_dispatch.rs"), "the stale child\n")
            .expect("the stale child");
        let original_main = "the unsplit main\n".to_string();
        let plan = Plan {
            main_out: "the split main\n".to_string(),
            children: vec![
                (
                    "crates/ferroan-region/src/circuit_dispatch.rs",
                    "the split child\n".to_string(),
                ),
                (
                    "crates/ferroan-region/src/scene_call.rs",
                    "the split scene\n".to_string(),
                ),
                (
                    "crates/ferroan-region/src/startup.rs",
                    "the split startup\n".to_string(),
                ),
            ],
            report: Vec::new(),
        };
        let original_children: Vec<(&'static str, Option<String>)> = vec![
            (
                "crates/ferroan-region/src/circuit_dispatch.rs",
                Some("the stale child\n".to_string()),
            ),
            ("crates/ferroan-region/src/scene_call.rs", None),
            ("crates/ferroan-region/src/startup.rs", None),
        ];
        let missing = dir.join("no-such-formatter");
        let code = write_and_format_region(
            &dir,
            &main_path,
            &plan,
            &original_main,
            &original_children,
            "2021",
            &missing,
        );
        assert_eq!(
            code,
            ExitCode::FAILURE,
            "the formatter failure fails the run"
        );
        assert_eq!(
            std::fs::read_to_string(&main_path).expect("the main"),
            original_main,
            "the main is back as the run found it"
        );
        assert_eq!(
            std::fs::read_to_string(src.join("circuit_dispatch.rs")).expect("the stale child"),
            "the stale child\n",
            "the stale child is back as the run found it"
        );
        assert!(
            !src.join("scene_call.rs").exists(),
            "the child the run created is removed again"
        );
        assert!(
            !src.join("startup.rs").exists(),
            "the child the run created is removed again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
