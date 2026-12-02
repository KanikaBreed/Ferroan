# Object say

`fields.txt` names the pin, source type 2, chat type 1, audible 1, and the 1024-byte API cut. `say.bin` is `Script running`. `over.bin` is 1025 ASCII bytes cut to 1024. `split.bin` is 1023 `a` bytes followed by U+00E9, with the split character dropped. `digest.sha256` covers the field text and those three files.

`wire.txt` names the same pins and the field lengths from `Utils.StringToBytes` (`StringToBytes1024`) and `Util.osUTF8Getbytes`. `wire-say.bin`, `wire-empty.bin`, `wire-nul.bin`, `wire-over.bin` and `wire-split.bin` are the message fields. `name.bin`, `name-empty.bin`, `name-nul.bin`, `name-long.bin` and `name-split.bin` are the sender-name fields. `wire.sha256` covers `wire.txt` and those ten files.

`tools/object-say-oracle` compiles Phlox `CapUtf8Bytes` at the Tranquillity pin, reads the chat enums, and compiles those two serializers from the pinned sources. The Rust test stores a prim, logs in a different viewer, and compares the returned packet with both fixtures. The packet is not queued on a viewer.
