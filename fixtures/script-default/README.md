# Default script texts

`lsl.txt` is `Constants.DefaultScriptText`. `lua.txt` is `DefaultLuaScript.Text`. Both are the bytes the oracle compiled from Tranquillity pin `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. Each `.sha256` is SHA-256 over that file. `tools/lsl-default-oracle` writes them. The Rust test feeds the bytes to the shim and checks channel 0 and `Script running`.
