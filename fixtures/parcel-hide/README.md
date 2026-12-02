# Parcel hide capture

`parcel-hide.cap` is the home region's UDP from one `cargo xtask live run parcel-hide grid --physics basicphysics` at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` (run `29600-2469761`). The run printed `parcel-hide: pass (the west viewer got the east avatar's full update and one kill and no appearance or animation, the east viewer got the west avatar's full update, appearance and STAND 1, and the east logout added the second kill)`. The raw file passed `ferroan-capture check` (131 records, replayed) and was then `ferroan-capture redact`ed: session and circuit ids are the placeholders and names are `Redacted` ([CAPTURES.md](../../docs/CAPTURES.md)). The agent ids are the harness accounts (`ESTATE_OWNER` and `CHAT_USER` in `xtask/src/live.rs`). The raw file is not stored.

The region is the 256 m home region split into two parcels (`fixtures/regionstore/hide.sql`). The west half keeps `SeeAVs` on. The east half turns it off. The owner logs in at (64, 128, 30) and the second account (`Chat Bot`) at (192, 128, 30) (`tools/bot/src/scenario/parcel_hide.rs`). The first viewer is given about two seconds after it is ready, so its `SendInitialData` finishes before the second login.

`ParcelHideThisAvatar` (`ScenePresence.cs` 275) then does this:

1. Each avatar's full `ObjectUpdate` goes to its own viewer and to the other one. The east avatar's update to the west viewer is followed by `KillObject` (`SendInitialAvatarDataToAllAgents` 4465, `SendKillTo` 7622).
2. The west avatar's `AvatarAppearance` and `STAND` sequence 1 go to both viewers. The east avatar's appearance and `STAND` go to its own viewer only (`SendAppearanceToAgent` 4552, `SendAnimPack` 4642).
3. The east account logs out. The west viewer gets a second `KillObject` for that local id. C# can also send the kill to the leaving viewer after its `LogoutReply` (TB87).

The capture does not record which circuit a datagram went to. The counts are the proof: two full updates each, two appearances and two `STAND` 1 for the west avatar, one appearance and one `STAND` 1 for the east avatar. Full updates and appearances are reliable and zero-coded. `AvatarAnimation` is reliable, not zero-coded, with no extra header. `KillObject` is reliable and not zero-coded.

`cargo xtask live run parcel-hide grid --region ferroan` compares the Ferroan run with this file (`xtask/src/parcel_hide_capture.rs`). Both captures must re-encode as they are. The bodies then match byte for byte: full updates with the local id, Z and the collision plane masked, appearances as they are, `AvatarAnimation` with every sequence number but 1 moved by one offset for the whole capture, and kills with the local ids zeroed. Ferroan sends two kills of the east avatar. A kill of the west avatar fails. `the_csharp_capture_hides_the_east_avatar` checks the file itself.

To record it again, under the shared live lock with a free port base and `UseSharedCompilation=false`:

```
FERROAN_LIVE_PORT_BASE=<base> cargo xtask live run parcel-hide grid --physics basicphysics
cargo run -p ferroan-capture -- check .scratch/live/runs/<base>-<pid>/grid/capture-udp.cap
cargo run -p ferroan-capture -- redact --in .scratch/live/runs/<base>-<pid>/grid/capture-udp.cap --out fixtures/parcel-hide/parcel-hide.cap
```

Read the redacted file before committing it. Keep `TMPDIR` and `CARGO_TARGET_DIR` under the worktree's `.scratch/`.
