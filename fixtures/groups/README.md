# Groups service HTTP fixtures

Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` replies for the nine read `METHOD` names of `POST /groups`, from the pinned `GroupsServicePostHandler` over `GroupsService` on SQLite. Every step is a 200 `application/xml`; the reply is hex so the bytes are exact.

| File | What it is |
| --- | --- |
| [service.json](service.json) | 72 exchanges, 29,157 reply bytes, on a copy of [os_groups_Store.db](../db/sqlite/os_groups_Store.db) version 2 and [GridUserStore.db](../db/sqlite/GridUserStore.db) |
| [seed.json](seed.json) | The rows both sides write before the first request: 6 groups, 6 roles, 9 memberships, 14 role memberships, 2 principals, 3 notices, 2 bans and 3 grid users |

The seed is written through each side's own production write path — the pinned `IGroupsData` and `IGridUserData` plugins on one side, `GroupsStore` and `GridUserStore` on the other — so the two agree because [Q33a's cross-read](../../xtask/README.md) proved those agree, not because both were hand-fed the same numbers. Both files are committed and the oracle writes temporary copies: the fixture databases are never seeded in place, and it removes them when it returns or throws. The two database files are the ones [fixtures/db/sqlite](../db/sqlite/README.md) describes.

What the seed is for:

* Six groups cover the branches the reads take. East is the listed group with four members, four roles and two bans. West is listed with an owner but no bans. Proxy is a group proxy, so `FindGroups` skips it whatever its member count. Bare has no member and no role, so four reads answer their empty reason. Hidden is unlisted, so only `GETGROUP` by id or name finds it. Sale `100% _off` carries the two `LIKE` metacharacters the search must escape.
* The Everyone role is the zero UUID in every group, and Proxy, Hidden and Sale name the zero UUID as their owner role. That is not a detail: OpenMetaverse's `UUID.IsZero` compares bytes, so a `4000-8000` spelling of zero is not zero, and `GroupRules.PowersOf` then matches the Everyone role against the owner role and answers `AllPowers`. The first recording of this fixture did exactly that and gave all three groups `18446744073709551615`.
* East's Owners role stores `0` for `Powers` and still answers `AllPowers` to its holder, because the owners role is the one the group names. The Public role carries `GroupPowers.MemberVisible` and the other three do not, which is what separates the three `GETGROUPMEMBERS` requesters and `GETROLEMEMBERS`.
* West's member selects a role West does not have, so `GroupTitle` comes back empty; its owner selects West's own Owners role. The fourth East member has no grid user row at all, and the three who do cover `Online`, `unknown` and `MM/dd/yyyy` — `1700000000` is `11/14/2023` in UTC, which is what `Util.ToDateTime` answers because it adds seconds to the Unix epoch.
* One notice carries `&`, `<`, `>` and a line feed in its subject and message, and one carries an attachment. Both answer all nine notice fields whether or not `HasAttachment` is set.

The cases cover the dispatcher's own paths (no `METHOD`, an empty body, an unknown method, `METHOD` as a list, `METHOD` not first), each read with its hit, its miss, its empty list and its missing key, an id that is not an id, an id in braces, an id as a list, and `FINDGROUPS` with no `Query` and with no `RequestingAgentID`. Those last three answer `Unknown method` rather than `Bad network data`: the pin's `if` at `GroupsServiceRobustConnector.cs` 905-907 has no `else`, so `FindGroups` runs and its `request["Query"]` throws into `Dispatch`'s catch. `FINDGROUPS` with `Query[]` answers `No hits`, because `.ToString()` on the list is searched as text.

`cargo xtask groups service-verify` checks the bytes and `cargo xtask groups service-generate` rewrites them; both need the .NET SDK and build the task clone under `.scratch/oracle-sources`. `crates/ferroan-services/tests/groups_service.rs` replays them through `GroupsHttp::into_router` and compares the status, the content type and the reply. The oracle is [tools/groups-oracle](../../tools/groups-oracle/README.md). MySQL and PostgreSQL replay the same forms under Q33f.
