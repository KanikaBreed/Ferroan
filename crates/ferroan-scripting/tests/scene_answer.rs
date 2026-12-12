// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q505's list answer push — the first scene answer of kind list in the
//! workspace, and the only test that crosses the shim's answer side: the
//! phlox replay matches the Rust `SceneAnswer` on the frame's own
//! request channel, which never reaches the push, and the refusal test
//! (`scene_refusal.rs`) never lets an answer through. What this drives is
//! the whole answer path a script sees: the dispatch's encoding of the
//! bridge's tree into the flat charged preorder block, the shim's table
//! build over it — the top-level count, each child's span, the nested
//! child's own count, the index bounds both loops check — and the free of
//! the block after the push, a double free of which aborts the process.
//!
//! The rezzed run is the entry that installs both halves of the scene
//! context — the bridge the thread was given and the owner the driven
//! session belongs to (Q432c) — around a plain run, and the script is Lua:
//! the engine's builtins declare only five of the row's eight functions,
//! so no LSL source can name `llGetLinkGLTFOverrides`, while Lua resolves
//! it on the `ll` table at runtime.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::scene_ids::SCENE_GET_LINK_GLTF_OVERRIDES;
use ferroan_scripting::{
    EngineLayout, ListValue, RezError, RezRouting, SceneAnswer, SceneBridge, SceneCall, SceneValue,
    ScriptThread,
};

/// The bridge answers the one call the script makes with a tree of the four
/// element kinds the assertion names — a text, two integers around a float,
/// and a nested list of a text and a float — so the push's span arithmetic
/// runs on a child it must step over. Any other call answers 0, which the
/// script never sees.
struct ListBridge;

impl SceneBridge for ListBridge {
    fn call(&self, call: SceneCall) -> SceneAnswer {
        if call.func == SCENE_GET_LINK_GLTF_OVERRIDES {
            SceneAnswer::Value(SceneValue::List(vec![
                ListValue::Text(b"base_color".to_vec()),
                ListValue::Int(7),
                ListValue::Float(0.0625),
                ListValue::List(vec![ListValue::Text(b"r".to_vec()), ListValue::Float(0.5)]),
                ListValue::Int(9),
            ]))
        } else {
            SceneAnswer::Value(SceneValue::Int(0))
        }
    }
}

/// The script inspects the delivered table — the length, each element's Lua
/// type and value, the nested list's own length and contents — and says the
/// one line.
const ANSWER_SOURCE: &[u8] = b"local list = ll.GetLinkGLTFOverrides(1, 0)\nlocal parts = {}\nparts[#parts + 1] = \"len=\" .. #list\nparts[#parts + 1] = \"1=\" .. type(list[1]) .. \":\" .. tostring(list[1])\nparts[#parts + 1] = \"2=\" .. type(list[2]) .. \":\" .. tostring(list[2])\nparts[#parts + 1] = \"3=\" .. type(list[3]) .. \":\" .. tostring(list[3])\nparts[#parts + 1] = \"4=\" .. type(list[4])\nlocal nested = list[4]\nparts[#parts + 1] = \"n=\" .. #nested .. \":\" .. tostring(nested[1]) .. \",\" .. tostring(nested[2])\nparts[#parts + 1] = \"5=\" .. type(list[5]) .. \":\" .. tostring(list[5])\nll.Say(0, table.concat(parts, \"|\"))";

/// The line the block marks: five elements, the text and the two integers
/// and the float delivered as Lua's own string and numbers, the nested list
/// as a table of two, and the fifth element after it — the span arithmetic
/// the push runs between them.
const ANSWER_SAY: &str =
    "len=5|1=string:base_color|2=number:7|3=number:0.0625|4=table|n=2:r,0.5|5=number:9";

#[test]
fn a_list_answer_crosses_the_shim_as_the_table_the_block_marks() {
    let mut worker = ScriptThread::start().expect("the script thread starts");
    worker
        .set_scene_bridge(Arc::new(ListBridge))
        .expect("the bridge installs");

    let (tx, rx) = mpsc::channel();
    worker
        .rez_script(
            505,
            ANSWER_SOURCE,
            false,
            RezRouting {
                object: 4242,
                flags: 0,
                layout: EngineLayout::new("InWorldz.Phlox"),
            },
            |_say| {},
            move |result: Result<_, RezError>| {
                let _ = tx.send(result);
            },
        )
        .expect("the rez is accepted");
    let say = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("the rez answered")
        .unwrap_or_else(|error| panic!("the script did not run clean: {error:?}"));
    assert_eq!(
        String::from_utf8_lossy(&say.message),
        ANSWER_SAY,
        "the delivered table is not the block the bridge answered"
    );
    worker.stop().expect("the thread stops");
}
