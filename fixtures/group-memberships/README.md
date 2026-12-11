# Remote parcel group memberships

The three XML files are HTTP response bodies from Robust's `GroupsServiceRobustConnector`. They were recorded at Pin8 (`c401bceecd1684832ae8ba86a31b5ee01a4ded7b`) and regenerated at Pin10 (`7dbaf74dd6d4c520d31875b7e37a31fade29323a`) by Q33d: all three came back byte for byte the same, so the bodies are unchanged and the pin move is recorded here rather than in a diff. The live comparison opens a disposable SQLite store with [these group memberships and roles](seed.sql). All identifiers are synthetic, and all access tokens are empty.

| Viewer | Robust's complete list |
| --- | --- |
| Member | East grants 33,554,440 from two roles. West grants zero. East is active and West still appears in the list. |
| Non-member | `RESULT=NULL` with `No memberships`, and an empty list on the region. |
| Owner | East grants 18,446,744,073,709,551,615 from its owners role, whose stored mask is zero. |

`seed.sql` is checked against the Pin10 migration on every regeneration: the oracle runs the plugin's own `os_groups_Store` migration first, reads the `migrations` row, applies the seed, and reads it again, and both must say version 2. A column the seed names that the migration dropped or renamed therefore fails the run instead of quietly changing a body.

The Local SQLite reader opens this same seed. `local_memberships_match_the_pin8_store` in `crates/ferroan-region` compares its three maps with the maps decoded from these XML bodies; the test keeps the pin its name was written against.

Two ways to refresh these files, both needing the .NET SDK and the task clone under `.scratch/oracle-sources`:

* `cargo xtask groups service-generate` is the cheap one. Its `memberships` mode drives the pinned handler over a loopback `BaseHttpServer` on a temporary copy of [os_groups_Store.db](../db/sqlite/os_groups_Store.db), seeds it with `seed.sql`, and sends the three forms `xtask/src/group_memberships.rs` checks the region sends: `AgentID={agent}&ALL=true&RequestingAgentID={nil}&METHOD=GETMEMBERSHIP`. `cargo xtask groups service-verify` compares the same three against the committed files.
* `cargo xtask live build` and `cargo xtask live group-memberships` under the shared live lock with a free port base and `UseSharedCompilation=false` are the ones that also prove the region's half. The region reader calls the pinned `GroupsServiceRobustConnector` through the capture proxy; the harness checks all three returned maps and the method, path and form bytes on every request, and saves the original response bodies in the reported scratch directory. To refresh from it, copy its three XML files here.

Replay the committed bodies with `cargo test -p ferroan-region groups::tests`.

`active-membership.json` is the active-membership recording (Q745), made at Pin10 (`7dbaf74dd6d4c520d31875b7e37a31fade29323a`) by `cargo xtask groups membership-generate` ([tools/groups-oracle](../../tools/groups-oracle/README.md), membership mode): the three seed agents' answers, Local through the pinned `GroupsService.GetAgentActiveMembership` and Remote through the pinned `GroupsServiceRemoteConnector` over the real `GETMEMBERSHIP` wire — the request bytes, the reply bytes and the parsed answer — the connector posting through a recording handler to the same `GroupsServicePostHandler` Robust would run, on loopback. `cargo xtask groups membership-verify` re-records and requires the committed file byte for byte. The two comparison tests read it from here: the local reader answers every recorded agent what the pin answers locally — the member's East membership, the owner's and the non-member's NULLs — and the remote reader posts the recorded request bytes and answers the recorded replies as the pin's connector read them. The owner's extended read, a principal row added past the recorded seed, stays a Ferroan-side check in the same test and says so.
