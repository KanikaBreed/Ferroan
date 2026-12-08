# Script oracle recordings

Written by [tools/script-oracle](../../tools/script-oracle/README.md) on a real Phlox engine at the `OpenSim-Tranquillity` pin in [REFERENCES.md](../../docs/REFERENCES.md) (`cargo xtask script-oracle generate`). `digest.txt` is SHA-256 of `default.txt` followed by `flood.txt`.

`default.txt` is the default script (P4.1d). `script` is SHA-256 of `Constants.DefaultScriptText`, the same bytes as [script-default/lsl.txt](../script-default/README.md). `prim` and `viewer` give the prim's name, id, owner and position and the two viewers' ids and positions. `event` lines are the events the script finished, in order, with `ran` or `dropped`. `said` is the channel and the message bytes in hex. Each `chat` line is one `SendChatMessage` the pin's `ChatModule` made to that viewer: chat type, source type, audible, source id, owner id, position, then the name and message bytes in hex. The far viewer has no line because it heard nothing. `queue` is what was left on the script's queue.

`crates/ferroan-client/src/chat.rs` `the_default_script_matches_the_phlox_recording` builds that prim and those viewers, runs the same source on the script thread, delivers the say, and compares every viewer's packets with the `chat` lines field for field.

`flood.txt` is P4.2's flood. `flood.lsl` is the script, asleep in `state_entry`. Each `post` line is one event posted while it slept, and whether Phlox queued or dropped it. `queue` lines are the script's queue afterwards, front first, each with the number of the post it came from. `crates/ferroan-scripting/src/events.rs` `the_flood_matches_the_phlox_recording` pushes the same posts into `EventQueue` and compares each answer and the queue left behind.
