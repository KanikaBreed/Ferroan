# Compressed split oracle

`cargo xtask compressed-split generate` writes [fixtures/compressed-split](../../fixtures/compressed-split/README.md).
`cargo xtask compressed-split verify` rebuilds those bytes and requires the same files.

The tool builds the pinned region, SQLite store and test helpers at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. It stores ordinary boxes, admits them with `AddRestoredSceneObject`, queues `PrimUpdateFlags.FullUpdate` and calls `FlushPrimUpdates`. That is the production sender: `CreateCompressedUpdateBlockZC` runs before the cut and again when the next packet starts (`LLClientView.cs` 5467–5477, 5481–5513).

`Scene.cs` 869 draws a random local-id start. The tool sets `m_lastAllocatedLocalId` so the first admitted part is local id 846599900. The smallest prefix that yields two compressed datagrams, each with a nonempty pending zero run, is fifteen parts: counts 14 and 1, carried zeros 4 and 4. The tool keeps those datagrams and their decoded blocks. It does not transcribe the split.
