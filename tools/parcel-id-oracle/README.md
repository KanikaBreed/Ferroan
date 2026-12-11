# Parcel-id oracle

`cargo`-free companion to Q701a (P5.11a), the `RemoteParcelRequest` cap's
`parcel_id` resolution. It records the ground truth the Rust ports assert in
`crates/ferroan-scene/src/land_id.rs` and `crates/ferroan-region/src/parcel_id.rs`,
so the packing, the clipped lookup and the LLSD reply are compared against the
pinned C# libraries and not a Ferroan round trip.

What it records, and where each piece comes from:

- **Synthetic fake ids.** `Util.BuildFakeParcelID(regionHandle, x, y)`'s 16-byte
  packing (`Source/OpenSim.Framework/Util.cs` 2484-2495) rendered by the real
  `OpenMetaverse.UUID`, for three region handles and the x/y a viewer can ask
  for, including the 256 m edge. The byte array is the pin's; only the rendering
  is delegated to the pinned assembly.
- **The LLSD reply.** `LandManagementModule.RemoteParcelRequest` 2286-2290 runs
  the real `LLSDxmlEncode2`, so a resolved id encodes as
  `<llsd><map><key>parcel_id</key><uuid>…</uuid></map></llsd>` and the zero id
  the cap falls back to encodes as `<uuid />`.
- **The clipped lookup.** `GetLandObjectClippedXY` 985-1018's round-half-to-even,
  clamp and divide by `Constants.LandUnit`, for points on and off the 256 m
  region. This is the clipped lookup the cap uses; it is distinct from the
  truncating `GetLandObject(float, float)`, which casts toward zero and returns
  null off-region.
- **The per-parcel extent.** `LandObject.UpdateGeometryValues` 1203-1253's
  lastX/lastY walk (x outer, y inner), so a parcel's fake id packs its final
  marked cell, not the click point.

The arithmetic pieces are copied verbatim from the pin below and cited in
`Program.cs`; the UUID rendering and `LLSDxmlEncode2` come from the
`UtopiaSkye.OpenMetaverse` 1.2.9 packages the pin references, so the recorded
bytes are the pinned ones.

KanikaBreed/OpenSim-Tranquillity @ `7dbaf74dd6d4c520d31875b7e37a31fade29323a`.

## Regenerating

The oracle is not wired into `cargo xtask`; run it with the .NET SDK directly.
It needs no reference checkout, only the two NuGet packages.

```
dotnet run --project tools/parcel-id-oracle -- generate fixtures/parcel-id
dotnet run --project tools/parcel-id-oracle -- verify   fixtures/parcel-id
```

`generate` writes `fixtures/parcel-id/cases.txt` and its `digest.txt`;
`verify` rebuilds the document and requires the same bytes. The committed
fixture is what the Rust tests' expected values come from.