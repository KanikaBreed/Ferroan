# Object say

`fields.txt` names the pin, source type 2, chat type 1, audible 1, and the 1024-byte API cut. `say.bin` is `Script running`. `over.bin` is 1025 ASCII bytes cut to 1024. `split.bin` is 1023 `a` bytes followed by U+00E9, with the split character dropped. `digest.sha256` covers the field text and those three files. `tools/object-say-oracle` compiles Phlox `CapUtf8Bytes` at the Tranquillity pin and reads the chat enums. The Rust test builds the same inputs and compares the captured packet.
