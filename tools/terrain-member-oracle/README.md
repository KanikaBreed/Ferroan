# Terrain-member oracle

Calls Pin9 `RAW32.LoadStream` on a generated 75,759,615-byte buffer and records the channel edge. The buffer is not written.

```
cargo xtask terrain-member generate
cargo xtask terrain-member verify
```

The task clones the pin under the worktree's `.scratch` and does not use the shared reference checkout. It does not start the live harness.
