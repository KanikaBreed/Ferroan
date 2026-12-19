# `yengine.state-queue`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `yengine.state-queue` | 1,024 events per `<EventQueue>` | `crates/ferroan-scripting/src/state_doc.rs` | hard | no | `RestoreEventQueue` (`XMRInstCtor.cs` 1238–1264) adds every `<Event>` child with no cap, and a restored queue is not the 64-event admission cap (P4.2), so a cascade of crossings could in principle grow one. The bound sits far above the live cap and above any queue a running script can build, and Ferroan refuses the 1,025th event. The writer charges the same count and refuses the 1,025th before it writes the queue. The readout's observed value is the event count the document carried. This is not a .NET refusal. |
