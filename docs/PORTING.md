# Porting rules

Ferroan is MIT ([D162](DECISIONS.md), which replaced the GPL-3.0-or-later of D4). A Rust file ported from C# is a derivative work of its source. These rules keep the licences and the trail back to each source intact. Ferroan's own code, and the `SPDX-License-Identifier` line that labels Ferroan's changes in a ported file, are MIT. A ported file also keeps its source's notice beside that line, and its ported part stays under that source's licence.

## Before porting

1. Use the pinned, clean checkouts in [REFERENCES.md](REFERENCES.md), never a working checkout with local changes.
2. Read the source files involved, and the tests that cover them.
3. Check each source file's header. Its licence must be one the table below allows.

| Source licence | Allowed | What the header keeps |
| --- | --- | --- |
| BSD-3-Clause (OpenSimulator, Halcyon, OpenMetaverse) | Yes | The original copyright lines and the BSD notice |
| MPL-2.0 (Tranquillity's own files) | Yes | The original copyright lines and the MPL notice; the ported file stays available under MPL-2.0 (MPL-2.0 applies file by file) |
| Apache-2.0 (Phlox) | Yes | The original notice, plus a statement that the file was changed |
| MIT (Luau, lsl-definitions, Linden's SLua, and the .NET parts [D131](DECISIONS.md) names) | Yes | The original copyright line and MIT notice |
| GPL-3.0-or-later (Aurora Viewer) | No. Reference only: name the Aurora file and revision a behavior was checked against, as `tools/bot/src/session.rs` does; the maintainer ruled that acceptable ([D162](DECISIONS.md)). Do not copy its code | A "references Aurora Viewer" line with the path and revision |
| LGPL-2.1 (Second Life viewer, Firestorm) | No. Read for protocol behavior only | Nothing |
| AGPL (Benthic) | No | Read for comparison only |
| Any other GPL-family licence | No | Nothing |
| None or unclear | No | Ask in the task's PR |

## File headers

A file ported from C#:

```rust
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// <the original licence notice, unchanged>
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 713857f10b8e91a639a967d4354a4682b080793c
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT
```

A Ferroan file whose behavior was checked against Aurora Viewer (reference only, no code copied):

```rust
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// The handshake order references Aurora Viewer
//   crates/aurora-net/src/session.rs
//   Aurora-Viewer/Aurora-Viewer @ 48cb76e830a13965ac080128bb874afedda86d69
// as a reference only, by the maintainer's ruling in D162.
```

A file written fresh:

```rust
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
```

A file drawn from several sources lists all of them.

`cargo xtask check` (and `--docs-only`) refuses a tracked file whose `SPDX-License-Identifier` names a GPL, LGPL or AGPL licence or another copyleft licence (GFDL, SSPL, EUPL, OSL, RPL, CPAL, or a Creative Commons share-alike licence such as `CC-BY-NC-SA`), and a locked dependency whose declared licence has no non-copyleft choice ([D162](DECISIONS.md)). Text that discusses those licences without an SPDX line is not affected.

## Assets

Textures, sounds, fonts, avatar definitions and default content have their own licences. Check each before copying, and record it in [NOTICE.md](../NOTICE.md).

## After porting

- Record any new source origin in [NOTICE.md](../NOTICE.md).
- Note the source revisions in the PR.
- Because of the freeze ([D7](DECISIONS.md)), check the C# history since the pinned revision for bug fixes, and carry them over.
- Record a bug found in the C# in [TRANQUILLITY_BUGS.md](TRANQUILLITY_BUGS.md). A pin move that brings in its fix regenerates the affected fixtures against the fixed behavior, changes Ferroan to match, and moves the row to Fixed.

Ferroan code is MIT, so it may be reused elsewhere, including in Tranquillity, as long as the MIT notice and any source notices a file carries come with it. Fixes found while porting still go to Tranquillity as separate C# changes ([D7](DECISIONS.md)).
