# `yengine.state-detects`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `yengine.state-detects` | 256 records per detect array, the top-level `<DetectArray>` and each event's own | `crates/ferroan-scripting/src/state_doc.rs` | hard | no | `RestoreDetectParams` (`XMRInstCtor.cs` 1271–1310) has no cap. A sensor reports up to 32 objects by default (the shipped `SensorLimit`), a touch one and a land collision none, so the bound sits above the shipped sensor cap with room for a configured one. It counts the records the document carries, skipped ones included, so a document cannot pay for a skipped record's parse by carrying a thousand of them. The writer counts the same records and refuses the 257th at the top level and inside one event alike, before it writes either. The readout's observed value is the record count the array carried. This is not a .NET refusal. |
