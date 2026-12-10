# ferroan-config

Reads Tranquillity's INI files the way Tranquillity does: Nini 0.9.2.16 for the text, then the region loader in `Source/OpenSim.Server.RegionServer/ConfigurationLoader.cs` or the grid loader in `Source/OpenSim.Server.GridServer/GridServerConfigSource.cs`. Both loaders are taken from OpenSim-Tranquillity `713857f10b8e91a639a967d4354a4682b080793c`.

Nini's source is not in this repository. `tools/config-oracle` calls the `nini-core` 0.9.2.16 package (X11 licence) and `OpenSim.Framework.Util.Glob`, and writes the resolved key/value set under `fixtures/config/`, and what `Util.Glob` and the .NET name matcher return under `fixtures/config/glob/`. The Rust tests compare against both.

## Overview

Tranquillity INI loading: Nini's parser, includes, and `${Section|key}` substitution. The region and grid loaders keep their different include order.

## What matches

- `;` starts a comment. `#` does not: a line that begins with `#` is a parse error, and `#` after a value stays in the value.
- The first copy of a key inside one file wins. A later file merged on top overwrites that key in place and appends new keys.
- A repeated section drops the earlier section and appends a new one, so the section moves to the end.
- Keys written before the first section are dropped. Names and values are trimmed. A section written `[ Startup ]` keeps the leading space.
- Quotes do not use backslash escapes. A quote that is not the first character ends the value.
- `${Section|key}` and same-section `${key}` are substituted, including forward references. Only the first two `|` pieces are used. An unclosed `${` is left as text. A missing key, a missing section, or a key that refers to itself is an error.
- `Include-*` values are loaded in the order the loaders load them. A missing file is a warning, reported once, using the include text from the INI. A wildcard with no match is silent. Several matches are merged in ordinal path order. The shipped includes match one file or none.
- The region loader merges its `inidirectory` after includes, so the directory wins. The grid loader expands includes after every base file, so an include wins over the directory. `region-directory` and `grid-include` lock that difference.
- The region loader treats a missing master as fatal and `inimaster = none` as "no master". The grid loader skips a missing master.
- `[Environment]` keys are replaced from the map passed to the loader. A name that is not in the map becomes `""`. The process environment is not read.
- `unknown_keys` lists keys in a section that the caller did not name. Loading still succeeds. Tranquillity has no matching "unknown key" warning.

## Differences that are deliberate

- An `http` or `https` include is `remote-include`. It is not fetched.
- `OpenSim.xml` is `xml-config`. It is not parsed.
- Substitution stops after 4096 steps on one value (`limit`, `expansion steps`, `config.expand-steps`), and a step's cost is charged against 64 MiB of substitution work for the whole pass (`limit`, `expansion work`, `config.expand-work`). A substitution whose next string would pass 16 MiB is `limit` (`expansion bytes`, `config.expand-bytes`) and is not allocated. The step count alone does not bound the work, because a step's cost is the value's length: a token whose replacement is another token keeps every step's result the same length, and 4096 of them walked a 15 MiB value for 213 s before the step cap stopped it. Nini has neither cap (TB251).
- An INI over 16 MiB, more than 8192 sections, more than 8192 keys in one section, more than 10000 sources, or more than 10000 glob matches is `limit`, reported as `config.ini-bytes`, `config.sections`, `config.keys`, `config.include-files` and `config.glob-matches`. A merged configuration holds the same 8192 sections and 8192 keys per section as one parsed file: `Config::merge` is what both loaders call once per source, it returned nothing and was bounded by nothing, and 800 files of 64 sections each took 14.3 s before Q587 capped it. The glob count is the 10,001st matching file, and the 10,001st matching directory at one level, refused before that path is stored.
- A glob pattern over 4,096 bytes is `limit` (`glob pattern`, `config.glob-pattern`) before any directory is read. `Util.Glob` has no length cap. Inside the cap, `glob.rs` ports `Util.Glob` and the .NET 10.0.14 steps under `Directory.GetFiles` (D160). Components split on `/`, and on Windows also on `\`; on Unix a `\` is a literal character of the name. `.` and `*.*` match every name, including `noext`. `?` is one UTF-16 code unit, so `?.ini` matches `é.ini` and not a character outside the BMP, and `??.ini` matches `a.ini` and `ab.ini`. On Unix, `<`, `>` and `"` stay literal. Case is ignored on Windows and macOS, as .NET ignores it there: `char.ToUpperInvariant` one unit at a time, and for a leading `*` with a literal tail, ordinal ignore-case that folds a surrogate pair (`*𐐨.ini` finds `abc𐐀.ini`). A NUL in a component, or on Windows a component such as `c:x`, is `include-path`, where .NET throws `ArgumentException`. Matching takes time proportional to the expression times the name. A real include such as `addon-modules/*/config/*.ini` matches the same paths as before.
- The region directory filter uses an ASCII case-insensitive `.ini` suffix. Tranquillity uses the culture's `ToLower()`. For the ASCII names in the shipped files the two agree. The suffix is compared over bytes, so a name whose last four bytes fall inside a multi-byte character is not matched; slicing the `&str` there panicked on `a` + U+00E9 + `b` + U+00E9 before Q587.
- Glob walks with `read_dir`. `*` matches a dotfile. The prefix before the first wildcard is canonicalized, so a Windows 8.3 name (`RUNNER~1`) or a symlink such as macOS `/var` becomes the directory name the walk will see. An entry is a directory when .NET's `FileSystemEntry.IsDirectory` says so: on Unix a directory or a symbolic link to one, on Windows the entry's directory attribute (a directory link or junction counts even when its target is gone). Every other entry, including a broken link, is a file, as `GetFiles` returns it. A Unix name is matched after UTF-8 decoding with U+FFFD for invalid bytes, and that decoded text is the path returned and the directory listed at the next level, as in .NET. So a directory whose name has invalid bytes is looked up under its U+FFFD form: an empty `tree/empty\xff` makes `tree/*/*.ini` fail with `io` (.NET `DirectoryNotFoundException`), and a symbolic link with such a name is a file.
- The grid directory pattern is case-sensitive `.ini` except on Windows, where both loaders compare ASCII case-insensitively. Tranquillity's grid `Directory.GetFiles(dir, "*.ini")` is case-sensitive on Linux.

## Shipped files

`region-shipped` and `grid-shipped` resolve the example INI files in the pinned checkout. Ordinary CI has no checkout, so those two Rust cases are skipped there; local Rust tests include them when `FERROAN_REF` (default `~/Git/reference`) holds an `OpenSim-Tranquillity` checkout at the revision in `fixtures/config/manifest.txt`. A checkout at another revision is skipped, so a stale local reference does not fail the suite. The [Linux live workflow](../../.github/workflows/live.yml) verifies all config fixtures through the C# oracle with the pinned checkout present. The example files contain published placeholder passwords (`ConsolePass` is `secret`, and similar). They are not live credentials.

Regenerate with `cargo xtask config generate`. That needs the .NET SDK 10 and does not write into the reference tree.
