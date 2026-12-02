# Hypergrid creator names

Run `cargo xtask creator-name generate` to write [names.json](../../fixtures/creator-name/names.json). Run `cargo xtask creator-name verify` to repeat the observations and require the same file. The runner builds the pinned `UserManagementModule` from a clean scratch checkout at the revision in [REFERENCES.md](../../docs/REFERENCES.md). It does not start a region. The live workflow runs `verify` in its "Verify the oracles" step.

The oracle does not call `Initialise`. That registers console commands and seeds the system users. It constructs `UserManagementModule`, sets the grid, the account service, the grid-user service, the scope and one scene by reflection, then calls `AddCreatorUser` for each load string and `GetUser`. `GetUser` is what `UUIDNameRequest` sends once a foreign creator is queued. A creator that was stored already tried is returned with no service call.

The gatekeeper is `http://127.0.0.1:8002`. Each case is one id. `loads` are the creator-data strings, in order, so a second load shows that an id already cached is kept. `account` is null or the account's first and last name. `gridUser` is null or the GridUser `UserID` string. `reply` is null when `GetUser` returns false, otherwise the first and last name it would send. `accountCalls` and `gridCalls` count the two service methods.

`loaded_creator_names_match_the_pin9_module` reads the file, inserts each load through `cache_creator`, and answers the id through the region's name cache. Its grid-user lookup parses the stored universal id with `GridHome::name_from`.
