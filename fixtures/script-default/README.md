# Default script texts

`lsl.txt` is `Constants.DefaultScriptText`. `lua.txt` is `DefaultLuaScript.Text`. Both are the bytes the oracle compiled from Tranquillity pin `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (Pin10). Each `.sha256` is SHA-256 over that file. `tools/lsl-default-oracle` writes them. The Rust test feeds the bytes to the shim and checks channel 0 and `Script running`.
