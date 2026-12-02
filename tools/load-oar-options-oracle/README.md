# load oar options oracle

`cargo xtask load-oar-options generate` builds this program against a task-owned clone of the pin and writes [fixtures/load-oar-options](../../fixtures/load-oar-options/README.md). `cargo xtask load-oar-options verify` rebuilds that file and requires the same bytes. The Linux live workflow runs `verify`.

The program calls `ArchiverModule.HandleLoadOarConsoleCommand` on an in-process scene and records whether the load started, the `[ARCHIVER MODULE]` lines, and `OptionException.Message`. Field values come from the same `NDesk.Options` prototypes, `Vector3.Parse`, `float.Parse` and `Math.Clamp` the command uses. The run fails if that copy disagrees with the command on the result or the lines. Culture is en-US. The scene user `Known Resident` is the fixture's fixed id. No archive is opened and no region is started.
