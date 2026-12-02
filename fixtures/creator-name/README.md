# Hypergrid creator names

`names.json` is the pinned `UserManagementModule.AddCreatorUser` and `GetUser` for the cases in [the oracle notes](../../tools/creator-name-oracle/README.md). The names are what `UUIDNameRequest` sends. A null reply is an id `GetUser` left unknown.

Regenerate it with `cargo xtask creator-name generate`. `cargo xtask creator-name verify` rebuilds the oracle and requires the same file. Neither command starts a region. `loaded_creator_names_match_the_pin9_module` replays the file through the region's creator cache.
