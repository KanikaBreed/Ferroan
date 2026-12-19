# `yengine.state-doc-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `yengine.state-doc-bytes` | 16,000,000 bytes per state document | `crates/ferroan-scripting/src/state_doc.rs` | hard | no | `LoadInitialState` reads the whole `.state` file with no cap (`XMRInstCtor.cs` 366–375), and the largest snapshot the migration codec accepts is 8 MiB (`yengine.migrate-bytes`), which base64-encodes to 11,184,812 characters. The wrapper adds the queue, the detect records, the plugins and the attributes around the blob, so this bound sits above that total and Ferroan refuses a longer document before it parses. The writer counts every text's exact escaped length and refuses past this before it builds the text, so a document the writer produces is one the reader accepts and a refusal materialises nothing past the bound. The readout's observed value is the document's length. This is not a .NET refusal. |
