// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TerrainError {
    #[error("terrain edge is outside 16..=4096 or is not a multiple of 16")]
    Edge,
    #[error("terrain blob exceeds the byte cap")]
    Blob,
    /// A `link_message` post's `str` is longer than
    /// [`ferroan_scripting::POST_LINK_TEXT_BYTES`]. Refused before the frame
    /// walks the targeted prim's items, because the script thread enforces the
    /// same cap only after the walk has handed it a post per item; reporting on
    /// `script.link-message-bytes` once here keeps one oversized fan-out from
    /// reading as one refusal per item. A post that reaches the script thread
    /// from elsewhere is still refused there, under the same limit id.
    #[error("link message text exceeds the byte cap")]
    LinkMessageText,
    #[error("terrain revision {0} is not Variable2D (22) or Variable2DGzip (23)")]
    Revision(i32),
    #[error("terrain blob is truncated or not gzip")]
    Damaged,
    #[error("terrain store: {0}")]
    Store(String),
    #[error("terrain frame stopped")]
    Stopped,
    #[error("terrain frame thread did not start")]
    Thread,
    #[error("terrain frame has no heightmap")]
    NoMap,
    #[error("scene inbound queue is full")]
    InboundFull,
    #[error("an object say is already in flight")]
    SayInFlight,
    #[error("RAW32 terrain could not be decoded")]
    Raw32,
    /// LLRAW terrain could not be decoded: the file runs out of stream at a
    /// cell's `ReadByte` (`LLRAW.cs` 164-176, where the pin's `BinaryReader`
    /// answers `EndOfStreamException` and `fixtures/llraw` records it), or the
    /// length cannot name a square. A body one to eleven bytes under the full
    /// square does not run out there: the last cell's `ReadBytes(11)` (173)
    /// short-reads and the pin answers a complete channel, as this loader
    /// does. A length whose square root will not cast to an `int` is
    /// refused here, as the RAW32 guard is, and a square trimmed above 4096
    /// reports `terrain.edge` before the allocation the pin makes.
    #[error("LLRAW terrain could not be decoded")]
    Llraw,
    /// The body decoded as no format the pin's Skia carries a codec for. The
    /// pin throws `IOException("Failed to decode image from stream")` here
    /// (`GenericSystemDrawing.cs` 106-107), and that is what a conformant
    /// baseline TIFF body gets at Pin10: the `libSkiaSharp.so` the pin builds
    /// against carries no `SkTiffCodec` ([D187](../../../docs/DECISIONS.md)).
    #[error("terrain image could not be decoded from its stream")]
    ImageDecode,
    /// A terrain image this loader will not carry: an edge outside 16..=4096, a
    /// decoder that answered a size other than the one the body's header
    /// declared, a cell count that will not fit a buffer, or a colour the
    /// palette's index would take out of range. Only the edge is a bound and
    /// only the edge reports, through `terrain.image-edge`, before an allocation;
    /// the counts cannot overflow behind the edge bound that already passed, and
    /// the rest are bodies and cells the pin's own code throws on rather than
    /// sizes this repository capped. The pin bounds none of them, because
    /// `LoadBitmap` (`GenericSystemDrawing.cs` 112-130) sizes the channel from
    /// whatever bitmap `SKBitmap.Decode` answered.
    #[error("terrain image is outside the edge and size bounds")]
    Image,
    /// `JPEG.LoadStream` (`JPEG.cs` 52-55), which throws
    /// `NotImplementedException`, and which `TerrainModule.LoadFromStream`
    /// catches at 465 to throw
    /// `TerrainException("unable to load heightmap: parser JPEG does not
    /// support loading")` at 468. The JPEG loader is save-only at this pin.
    #[error("the JPEG terrain loader does not support loading")]
    JpegLoadUnsupported,
    /// This repository's encoder could not write the bitmap the pin's loader
    /// encodes. The pin's encoder is Skia's and Ferroan links none, so a
    /// failure here is Ferroan's own and has no counterpart at the pin.
    #[error("terrain image could not be encoded: {0}")]
    ImageEncode(String),
    /// A `.ter` body that ended mid-chunk, mid-`ALTW` or with no `ALTW` at
    /// all. The pin's `BinaryReader` throws `EndOfStreamException` there
    /// (`Terragen.cs` 194-205: the typed reads throw, and the loop at a true
    /// end of file reads a zero-byte tag that falls to the default arm's
    /// `ReadInt32`), and the fixture records both throws.
    #[error("terrain Terragen body ended before the loader did")]
    TerragenTruncated,
    /// An edge a `.ter` body declares outside 16..=4096, refused before the
    /// cell buffer is allocated and reported through `terrain.terragen-edge`.
    /// The pin answers these bodies with its own throws — an edge under the
    /// floor throws `IndexOutOfRangeException` on the first cell, because
    /// `TerrainData` sizes its taint array `SizeX / 16 * SizeY / 16` words and
    /// answers zero under the floor, and a negative edge throws
    /// `OverflowException` in the array construction — or, for a zero edge,
    /// with an empty channel; the fixture records which.
    #[error("terrain Terragen edge is outside 16..=4096")]
    TerragenEdge,
    /// A value the pin's `Convert.ToInt16` refuses in `SaveStream`
    /// (`Terragen.cs` 279, 280 and 296): a scale, a base, a width or a
    /// non-finite elevation outside `Int16` after its half-to-even rounding.
    /// The pin throws `OverflowException` there, measured on net10.0 for NaN,
    /// both infinities and 40000; the payload names the value that crossed.
    #[error("terrain Terragen save: {0} is outside Int16")]
    TerragenRange(String),
    /// The region ini's OSSL gate could not be read: `AllowOSFunctions` or
    /// `PermissionErrorToOwner` is neither `true` nor `false`. The pin's
    /// `PhloxEngine.Initialise` throws there, and the region does not start.
    #[error("OSSL configuration: {0}")]
    Ossl(#[from] ferroan_scripting::OsslConfigError),
    /// The region ini's engine throttles could not be read:
    /// `FormatStringThrottle` or `ChatThrottle` is neither `true` nor
    /// `false`. The pin's `PhloxEngine.Initialise` throws there too
    /// (`PhloxEngine.cs` 304, 310), and the region does not start (Q348).
    #[error("engine throttle configuration: {0}")]
    EngineThrottle(#[from] ferroan_scripting::EngineThrottleError),
    /// The region ini's simulator environment could not be read: a
    /// `[Chat]` distance Nini's `GetInt` cannot convert. The pin's
    /// `PhloxEngine.Initialise` throws there (`PhloxEngine.cs` 279-285),
    /// and the region does not start (Q460).
    #[error("simulator configuration: {0}")]
    SimulatorConfig(String),
    /// The region ini's `[Startup] UpdateTerrainEveryNFrames` could not be
    /// read: it is not a signed integer, or outside 1..=1000000. The frame's
    /// terrain tick divides by it (`Scene.cs` 1775), so the region does not
    /// start, as the backup interval does not (`region.backup-frames`, Q382).
    #[error("terrain tick configuration: {0}")]
    TerrainConfig(String),
    /// The region ini's notecard knobs could not be read: `NotecardThrottle`,
    /// `NotecardPause` or `NotecardCache` is neither `true` nor `false`, or
    /// `NotecardLineReadCharsMax` is not a signed 32-bit integer. The pin's
    /// Nini reads throw the same way (`PhloxEngine.cs` 304-323, the lazy cap
    /// at `LSLSystemAPI.cs` 466-485), and the region does not start (Q375).
    #[error("notecard configuration: {0}")]
    Notecard(#[from] crate::notecard::NotecardConfigError),
}

#[derive(Debug, Error)]
pub enum ObjectError {
    #[error("region store: {0}")]
    Store(String),
    #[error("region prim count {observed} exceeds {configured}")]
    Objects { configured: u64, observed: u64 },
    #[error("unreadable prim row count {observed} exceeds {configured}")]
    Unreadable { configured: u64, observed: u64 },
    #[error("linkset prim count {observed} exceeds {configured}")]
    Linkset { configured: u64, observed: u64 },
    #[error("task inventory count {observed} exceeds {configured}")]
    TaskItems { configured: u64, observed: u64 },
}
