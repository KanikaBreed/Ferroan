# `yengine.state-plugins`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `yengine.state-plugins` | 1,024 entries per `<Plugins>` list | `crates/ferroan-scripting/src/state_doc.rs` | hard | no | `CreateFromData` (`AsyncCommandManager.cs` 425–461) consumes a flat tag/count/values list with no cap. One listen serializes to seven values (`ListenerInfo.GetSerializationData`, `WorldCommModule.cs` 1052–1066) and the shipped cap is 65 listens per script (`script.listen-per-script`), so a full listener block is 457 entries; the bound sits above that plus a timer and a sensor block and refuses past it. The writer charges the same count and refuses the 1,025th entry before it writes it. The readout's observed value is the entry count the list carried. This is not a .NET refusal. |
