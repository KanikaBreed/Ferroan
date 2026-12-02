# Terrain-member oracle

Calls Pin9 `RAW32.LoadStream` on a generated 75,759,615-byte buffer and records the channel edge. It then loads constant-height RAW32 members into two Pin9 test scenes in west, east, west order. After each load it reads the baked height from that scene’s simulation data service.

```
cargo xtask terrain-member generate
cargo xtask terrain-member verify
```

The task clones the pin under the worktree's `.scratch` and does not use the shared reference checkout. It does not start the live harness.
