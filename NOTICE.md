# Notices

Copyright (c) 2026 Ferroan contributors.

Ferroan is licensed under the MIT License; see [LICENSE](LICENSE). It is provided without warranty, as the licence describes. Ferroan was GPL-3.0-or-later until [D162](docs/DECISIONS.md) (9 December 2026).

Code ported or copied from other projects keeps the copyright and licence notices of its source, as listed below and in the header of each such file. All of those licences are permissive (BSD-3-Clause, MIT, Apache-2.0) or file-level (MPL-2.0), so their code can form part of Ferroan's MIT-licensed work while each such file keeps its own licence. No GPL, LGPL or AGPL code is copied into Ferroan; `cargo xtask check` refuses a GPL-family SPDX header and a copyleft-only dependency ([D162](docs/DECISIONS.md)).

Every attribution record of the sections below — the porting sources, the native libraries, the sources not used, the compatibility follow-ups and the names — is one file under [notice/](notice/), one file per entry; `cargo xtask docs notices` prints them all. The porting-sources and native-libraries tables are the licence listing, not records: they stay in this file, as the paragraph above says. A new record adds its own file there and edits no other entry or this file.
## Porting sources

| Source | Licence | Text | How Ferroan uses it |
| --- | --- | --- | --- |
| [OpenSim Tranquillity](https://github.com/OpenSim-NGC/OpenSim-Tranquillity): OpenSimulator code, copyright Contributors, http://opensimulator.org/ | BSD-3-Clause | [licenses/OpenSimulator-BSD-3-Clause.txt](licenses/OpenSimulator-BSD-3-Clause.txt) | Behavior reference and porting source |
| Tranquillity's own changes and new files, copyright Utopia Skye LLC, Legion Builds and others | MPL-2.0 | [licenses/MPL-2.0.txt](licenses/MPL-2.0.txt) | Porting source. MPL-2.0 applies file by file: the ported files keep their MPL notices and stay MPL-2.0 inside the MIT-licensed work |
| InWorldz Halcyon (in Tranquillity) | BSD-3-Clause | [licenses/Halcyon.txt](licenses/Halcyon.txt) | Porting source |
| HalcyonGrid/phlox (in Tranquillity) | Apache-2.0 | [licenses/Phlox.txt](licenses/Phlox.txt) | Porting source for the script host. Q362's `crates/ferroan-scripting/src/functions/mod.rs` and `src/functions/net.rs` port `iwParseString2List`, `ParseString2ListApply` and `AutoCastString` (`LSLSystemAPI.cs`), `GetLSLIntegerItem` (`LSLList.cs`) and `CastToInt` and `Fixed` (`Encoding.cs`) from that tree at Pin10. Q363's `crates/ferroan-scripting/src/functions/lists.rs` ports `listCompare`, `iwMatchList`, `iwListIncludesElements`, `iwReverseList`, `iwListRemoveElements` and `iwListRemoveDuplicates` (`LSLSystemAPI.cs`), `GetSublist` and the five element getters (`LSLList.cs`), `Append` and the two checking constructors (`LSLList.cs`) and `CalcSizeOf` (`MemoryCalc.cs`) from that tree at Pin10; Q354 extends `net.rs` to `CastToFloat`, the five- and six-digit `Fixed` forms and `SplitLslTuple`, `TryParseLslVector`, `TryParseLslRotation` and `TryParseFrameworkSingle` (`Encoding.cs` 85-227) |
| Luau and lsl-definitions (in Tranquillity) | MIT | [licenses/Luau.txt](licenses/Luau.txt), [licenses/lsl-definitions.txt](licenses/lsl-definitions.txt) | Porting source |
| [OpenSim-NGC/libopenmetaverse](https://github.com/OpenSim-NGC/libopenmetaverse), the OpenMetaverse library Tranquillity uses, copyright openmetaverse.co and contributors | BSD-3-Clause | [licenses/OpenMetaverse-BSD-3-Clause.txt](licenses/OpenMetaverse-BSD-3-Clause.txt) | Porting source for types, packets and LLSD. `crates/ferroan-types` `wire.rs`, `texture.rs`, `extra.rs` and `shape.rs` are ported from that tree at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`. `crates/ferroan-scripting/src/functions/omv.rs` (Q362) ports `Vector3.TryParse`, `Quaternion.TryParse`, `UUID.TryParse` and their hex and dash helpers from that tree. `crates/ferroan-scene/src/inventory_rez.rs` (Q73) ports the `Matrix4.CreateFromQuaternion` axes (`AtAxis`, `LeftAxis`, `UpAxis`) and `UtilsConversions.BytesToString` from that tree. `crates/ferroan-protocol/message_template.msg` uses `data/message_template.msg` at that revision, plus the one Tranquillity block described below |
| [Aurora Viewer](https://github.com/Aurora-Viewer/Aurora-Viewer), copyright the Aurora Viewer contributors | GPL-3.0-or-later | Not included: no Aurora code is copied | Reference only ([D162](docs/DECISIONS.md)): the bot's handshake order in `tools/bot/src/session.rs` and its throttle rates reference Aurora, which the maintainer ruled acceptable on 9 December 2026. The earlier adaptations in `ferroan-llsd`, `ferroan-protocol`, `ferroan-types` and `tools/bot` were rewritten from the BSD sources (Q405 to Q408) |
| [dotnet/runtime](https://github.com/dotnet/runtime) `System.Text.RegularExpressions` at tag `v10.0.14`, copyright .NET Foundation and Contributors | MIT | [licenses/dotnet-runtime-MIT.txt](licenses/dotnet-runtime-MIT.txt) | Porting source for the pattern parser, for `Regex.Escape` (`RegexParser.Escape`) and for the match count (`MatchCollection.GetMatch`, `RegexRunner.InitializeTimeout`) Q347 added. The C# source is not copied |
| [dotnet/runtime](https://github.com/dotnet/runtime) `System.Text` composite formatting and standard numeric formats at tag `v10.0.14`, copyright .NET Foundation and Contributors | MIT | [licenses/dotnet-runtime-MIT.txt](licenses/dotnet-runtime-MIT.txt) | Porting source for `string.Format` items and standard numeric specifiers. The C# source is not copied |
| [dotnet/runtime](https://github.com/dotnet/runtime) culture-aware string behaviour (`String.IndexOf`, `String.Normalize`, `String.ToUpper`/`ToLower`) of the .NET 10 runtime the Q362 probes ran on, copyright .NET Foundation and Contributors | MIT | [licenses/dotnet-runtime-MIT.txt](licenses/dotnet-runtime-MIT.txt) | Recording source. Q362's `crates/ferroan-scripting/src/functions/dotnet_tables.rs` records the probed behaviour — the completely ignorable code points, the canonical decompositions, the code points that reject a match before or after one, and the case mappings under the en-US culture the recording's harness sets — as tables, and keeps that notice. Q347's `crates/ferroan-scripting/src/functions/regex.rs` walks the two comparison tables for the culture-aware `StartsWith` and `EndsWith` of `iwMatchString` types 0 and 1, and the search table for its type -2. The runtime's source is not copied |
| [dotnet/runtime](https://github.com/dotnet/runtime) `System.Private.Uri` host-name classification — `Uri.CheckHostName`, `DomainNameHelper.IsValid`, `IPv6AddressHelper.IsValid`, `IPv4AddressHelper` and `UriHelper.Unreserved` — and `Uri.UnescapeDataString` (`UriExt.cs` 574, `UriHelper.cs` 380, `PercentEncodingHelper.cs` 12) — at tag `v10.0.15`, copyright .NET Foundation and Contributors | MIT | [licenses/dotnet-runtime-MIT.txt](licenses/dotnet-runtime-MIT.txt) | Porting source for Q29d's `crates/ferroan-services/src/grid/host_name.rs`, the host gate behind `RegionURI`, and for the `unescape_data_string` port in `region_uri.rs` beside it. `crates/ferroan-llsd/src/dotnet_uri.rs` ports three of the same files at tag `v10.0.14` for `new Uri`; both revisions are recorded here and in the headers of the two ports, and the Q29d probe ran on the 10.0.15 runtime. |
| [dotnet/runtime](https://github.com/dotnet/runtime) `System.Text.Json` on .NET 10, copyright .NET Foundation and Contributors | MIT | [licenses/dotnet-runtime-MIT.txt](licenses/dotnet-runtime-MIT.txt) | Porting source for the JSON getters' parse and read semantics. The C# source is not copied |
| [dotnet/runtime](https://github.com/dotnet/runtime) `System.Collections.Generic.ArraySortHelper` at tag `v10.0.14`, copyright .NET Foundation and Contributors | MIT | [licenses/dotnet-runtime-MIT.txt](licenses/dotnet-runtime-MIT.txt) | Porting source for the list-statistics sort. The C# source is not copied |
| Second Life viewer and Firestorm, copyright Linden Research, Inc. and The Phoenix Firestorm Project, Inc. | LGPL-2.1 | [licenses/LGPL-2.1.txt](licenses/LGPL-2.1.txt) | Protocol behavior, read for context only. Nothing is copied: the message template layouts once taken from it were re-derived from Tranquillity in Q409 |
| DejaVu Sans font: fonts are (c) Bitstream, DejaVu changes are in the public domain, glyphs imported from Arev fonts are (c) Tavmjong Bah | Bitstream Vera License (permissive; redistribution with the notices; DejaVu changes public domain) | [licenses/DejaVuSans-Bitstream-Vera.txt](licenses/DejaVuSans-Bitstream-Vera.txt) | The one font file both sides name: committed at `fixtures/vector-render/fonts/DejaVuSans.ttf`, SHA-256 `6038a160b491e121c1f12c7bccb4a9c8730296e3adc1086a059404ed84b7451c`, 759,720 bytes, recorded in `fixtures/vector-render/draw.json` and opened and hashed by the `crates/ferroan-modules` replay. Q602 (P5.61) records it; Q603 (P5.61a) rasterises with it. |

## Native libraries

| Name | Licence | Text |
| --- | --- | --- |
| `oxijolt-sys` 1.6.0 | MIT OR Apache-2.0 | [licenses/oxijolt-sys-MIT.txt](licenses/oxijolt-sys-MIT.txt), [licenses/oxijolt-sys-Apache-2.0.txt](licenses/oxijolt-sys-Apache-2.0.txt) |
| Jolt Physics 5.6.0 | MIT | [licenses/Jolt-Physics-MIT.txt](licenses/Jolt-Physics-MIT.txt) |
| joltc `886e0886` | MIT | [licenses/joltc-MIT.txt](licenses/joltc-MIT.txt) |

| Name | Licence | Text |
| --- | --- | --- |
| SLua `a02d459a` | MIT | [licenses/slua-MIT.txt](licenses/slua-MIT.txt) |
| Lua.org, PUC-Rio | MIT | [licenses/slua-Lua.org.txt](licenses/slua-Lua.org.txt) |
| Tailslide | MIT | [licenses/tailslide-MIT.txt](licenses/tailslide-MIT.txt) |
| Tailslide notice | upstream notice | [licenses/tailslide-NOTICE.txt](licenses/tailslide-NOTICE.txt) |

## Not used as sources

## Compatibility follow-ups

## Names
