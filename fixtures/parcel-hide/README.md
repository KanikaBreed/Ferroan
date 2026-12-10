# Parcel hide capture

`parcel-hide.cap` is the home region's UDP from one `cargo xtask live run parcel-hide grid --physics basicphysics` at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (run `27616-2249555`). The run printed `parcel-hide: pass (the login hide held, the west viewer's walk across the border showed the east avatar on the way in and got its kill on the way out, and the east logout added the third kill)`. The raw file passed `ferroan-capture check` (388 records, replayed) and was then `ferroan-capture redact`ed: session and circuit ids are the placeholders and names are `Redacted` ([CAPTURES.md](../../docs/CAPTURES.md)). The agent ids are the harness accounts (`ESTATE_OWNER` and `CHAT_USER` in `xtask/src/live.rs`). The raw file is not stored.

The region is the 256 m home region split into two parcels (`fixtures/regionstore/hide.sql`). The west half keeps `SeeAVs` on. The east half turns it off, at the border x = 128 m. The owner logs in at (64, 128, 30) and the second account (`Chat Bot`) at (192, 128, 30) (`tools/bot/src/scenario/parcel_hide.rs`). The first viewer is given about two seconds after it is ready, so its `SendInitialData` finishes before the second login.

`ParcelHideThisAvatar` (`ScenePresence.cs` 275) then does this:

1. Each avatar's full `ObjectUpdate` goes to its own viewer and to the other one. The east avatar's update to the west viewer is followed by `KillObject` (`SendInitialAvatarDataToAllAgents` 4475, `SendKillTo` 7632).
2. The west avatar's `AvatarAppearance` and `STAND` sequence 1 go to both viewers. The east avatar's appearance and `STAND` go to its own viewer only (`SendAppearanceToAgent` 4562, `SendAnimPack` 4652).
3. The west avatar walks the border east and back, holding `AGENT_CONTROL_AT_POS` and then `AGENT_CONTROL_AT_NEG` (`Dir_Vectors` 395, the walk speed `AgentControlMidVel` 2.4576 m/s). `ParcelCrossCheck` (7415) shows the east avatar to the west viewer on the way in (`p.SendViewTo(this)` 7581: full update, appearance and `STAND` again, with the same local id the kill dropped) and kills it for the west viewer on the way out (`p.SendKillTo(this)` 7562). The walk adds `WALK` and stand animation packs for the west avatar; their number follows each side's frame timing.
4. The east account logs out. The west viewer gets a third `KillObject` for that local id. C# can also send the kill to the leaving viewer after its `LogoutReply` (TB87).

The capture does not record which circuit a datagram went to. The counts are the proof: two full updates for the west avatar and three for the east (the login pair and the walk-in show), two appearances each, the west avatar's two login `STAND` 1 packs plus its walk's movement packs, and two `STAND` 1 for the east avatar. Full updates and appearances are reliable and zero-coded. `AvatarAnimation` is reliable, not zero-coded, with no extra header. `KillObject` is reliable and not zero-coded.

`cargo xtask live run parcel-hide grid --region ferroan` compares the Ferroan run with this file (`xtask/src/parcel_hide_capture.rs`). Both captures must re-encode as they are. The bodies then match byte for byte: full updates with the local id, Z and the collision plane masked, appearances as they are, the west avatar's login `AvatarAnimation` pair with every sequence number but 1 moved by one offset for the whole capture, and kills with the local ids zeroed. The walk packs are checked per side as `STAND`/`WALK` lists with at least one `WALK`, not against each other, because their count follows the frame timing. Ferroan sends three kills of the east avatar (the login hide, the walk-out and the logout). A kill of the west avatar fails. `the_csharp_capture_hides_the_east_avatar_and_walks_the_border` checks the file itself.

To record it again, under the shared live lock with a free port base (a multiple of 32, as `FERROAN_LIVE_PORT_BASE` or `--port-base`) and `UseSharedCompilation=false`:

```
FERROAN_LIVE_PORT_BASE=<base> cargo xtask live run parcel-hide grid --physics basicphysics
cargo run -p ferroan-capture -- check .scratch/live/runs/<base>-<pid>/grid/capture-udp.cap
cargo run -p ferroan-capture -- redact --in .scratch/live/runs/<base>-<pid>/grid/capture-udp.cap --out fixtures/parcel-hide/parcel-hide.cap
```

Read the redacted file before committing it. Keep `TMPDIR` and `CARGO_TARGET_DIR` under the worktree's `.scratch/`.