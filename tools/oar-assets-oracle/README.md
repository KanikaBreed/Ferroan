# OAR asset oracle

`cargo xtask oar-assets generate` builds this program against a task-owned clone of the pinned Tranquillity tree and writes `fixtures/oar-assets/load.json`. `cargo xtask oar-assets verify` rebuilds that record and requires the same bytes.

The program calls `ArchiveReadRequest.loadNeededAssets` (the private method) in batches of 32, the same chunk `DearchiveRegion` uses. It does not place objects or start a region. Two captures are named on each case:

- `existence-reply` asks `AssetsExist` and uploads only a missing asset. A null reply or a reply whose length is not the id count fails that batch and uploads nothing from it.
- `forced-cache` uploads every parsed asset and then caches it. `AssetsExist` is not called.

An object asset goes through `TryUploadAsset`, which rewrites it with `ModifySerializedObject` and `ModifySceneObject`. No account or group is present, so the stranger owner becomes the estate owner and the group becomes the zero id. The stored bytes are what Pin9's original-XML writer emits after that rewrite.

`trailing-unit` is a dashed id with one extra non-space unit. `UUID.TryParse` rejects it, so it is a failed restore and is not passed to `AssetsExist`. `trailing-nul` is an object asset whose bytes are the original XML plus two NULs. `Utils.BytesToString` drops one trailing NUL. Pin9 still parses the document and stores the rewritten object, the same bytes as the clean object. `embedded-nul` inserts one NUL after `<Name>`. Pin9's reader throws, the upload fails, and nothing is stored. `coalesced-trailing-nul` is one group written by `CoalescedSceneObjectsSerializer.ToXml`, plus two NULs. `XmlDocument.LoadXml` accepts the leftover NUL after `</CoalescedObject>`, and Pin9 stores the rewritten coalesced object. Text after the root still loads, which is the `trailing-nul` and `coalesced-trailing-nul` cases.
