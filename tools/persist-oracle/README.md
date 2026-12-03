# Persist oracle

`cargo xtask persist verify` builds this program against the pinned Tranquillity
checkout and runs `SQLiteSimulationData`. It compares the committed fixture
and does not replace it. `cargo xtask persist generate` writes that fixture.
`write` stores one linkset (a parent and a child), one notecard in the child's
task inventory, and one default parcel, then prints the `LoadObjects` and
`LoadLandObjects` snapshot. `read` prints that snapshot for a file this program
or Ferroan already closed. `remove` calls `RemoveObject` for the seeded group
and prints the snapshot again. `schema` only creates an empty region store.
`edit` takes a UTC tick count and assigns its low 32 bits to every part. That
single assignment is the column comparison. Pin9's `Copy` reads the clock
inside each part (`SceneObjectPart.cs` 2475).

The parcel is a `LandData` from the constructor, with the 256 m full-region
bitmap (512 bytes of `0xFF`), area 65536, local id 1, and the caller's owner,
global id and claim date. `StoreLandObject` receives those through a small
`ILandObject`. `LandObject`'s constructor still touches the scene when the
scene is null, so this program does not construct one. No access row is
written. The snapshot is the evidence that C# reads the file Ferroan wrote,
and that Ferroan's load of the C# file wrote those same objects back.
