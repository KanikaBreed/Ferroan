# `yengine.state-params`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `yengine.state-params` | 64 parameters per queued `<Event>` | `crates/ferroan-scripting/src/state_doc.rs` | hard | no | `RestoreEventQueue` reads every `<param>` child with no cap. The largest LSL event signature takes a handful (an `http_response` five), and the bound refuses the 65th parameter of one event. The writer charges the same count per event and refuses before it writes the 65th. The readout's observed value is the parameter count the event carried. This is not a .NET refusal. |
