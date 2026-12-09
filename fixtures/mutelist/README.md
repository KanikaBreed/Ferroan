# Mute-list HTTP fixtures

Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` answers `POST /mutelist`, and these are the bytes it answered.

| File | Backend | `MuteListStore` version |
| --- | --- | --- |
| [service.json](service.json) | SQLite, a copy of [MuteListStore.db](../db/sqlite/MuteListStore.db) | 1 |
| [service-mysql.json](service-mysql.json) | MySQL 8.4 | 1 |
| [service-postgres.json](service-postgres.json) | PostgreSQL 16 | 2 |

Each file has 57 steps and the rows the run leaves behind: three on SQLite, five on MySQL and PostgreSQL. The first seven steps delete the seven ids this fixture owns, so a replay starts from the same table on a database another run left behind. The other 50 record the request — the form body, whether it carried `X-SecondLife-Shard`, the status, the content type and the reply as lowercase hex — and, where the step matters, the whole `MuteList` table afterwards with every column cast to text. A seed step records its own statement, which quotes every column on PostgreSQL and leaves them plain on the other two.

The ids are `11111111-1111-4111-8111-111111111111` through `44444444-4444-4444-8444-444444444444` as agents and `aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa` and `bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb` as mutes, plus one row whose `MuteID` the fixture seeds as `not-a-uuid`.

Where the three backends disagree, and the step that shows it:

- SQLite's `MuteList` keys on `AgentID` alone, so a second mute of one agent replaces the first (TB262). "update the second mute" leaves one row on SQLite and two elsewhere, "get both mutes" answers one line on SQLite and two elsewhere, and "delete the second mute" then answers Failure on SQLite, because the row it names is already gone. The same key is why "update with no type or flags" costs agent `B` its `Gamma` mute and "delete the other agent's mute" answers Failure there.
- A row whose `MuteID` is not a uuid reads as the zero uuid on SQLite and PostgreSQL and makes the whole `get` for that agent answer Failure on MySQL (TB263), whose row converter sets the field from `DBGuid.FromDB` and leaves it null. The handler refuses to store such a row, so the fixture seeds it with a statement. "get the mute id that is not a uuid".
- `Delete` of a mute that is not there answers Success on PostgreSQL, which ignores the row count, and Failure on SQLite and MySQL. "delete a mute that is not there", "delete with no name", "delete the fourth agent's mute".
- `MuteName` is `varchar(64)`, which SQLite does not enforce: a 65-character name is stored and returned there and refused by MySQL and PostgreSQL. "update with a 65 character name".
- The shard-header step answers 403 `text/plain` with an empty body on all three, and an empty body answers Failure.

The crc round trip is the same on all three and is recorded because the port computes the crc itself: "get the list" answers the base64 of `"{type} {id} {name}|{flags}\n"` per row, "get the list with its crc" — the crc of that text, computed with the pin's own `Crc32.Compute` — answers the single byte `1`, and "get the list with a crc of one" answers the list again, because a crc that does not match is answered with the list whatever it is. "get with a spaced crc" (`%200`) parses as `0` and answers the empty list.

The integer parsers are narrower than `char.IsWhiteSpace`, and the fixture records each edge the handlers reach: `UInt32.TryParse` accepts a leading minus sign only on a zero value and a NUL only at the end after its whitespace, so "get the list with a minus-zero crc" (`-0`) and "get the list with a NUL-terminated zero crc" (`0%00`) parse to `0` and answer the list, where "get with a negative crc" (`-1`) answers Failure. `Int32.TryParse` carries the same edges into `mutetype`: "update with a non-breaking-space type" answers Failure and stores nothing, while "update with a NUL-terminated type" parses to `1` and stores its row — that last step adds agent `D`'s `Theta` row, which on SQLite's `AgentID`-only key replaces the row seeded as `not-a-uuid` and on the other two sits beside it.

One step pins the clock. "update without a stamp" omits `mutestamp`, so the handler chooses `Util.UnixTimeSinceEpoch()`; the oracle samples the clock before the request and fails the run when the row's stamp is not that same second, so a step that crossed a boundary is rerun rather than recorded. The number the fixture carries is the fixed `1700000008`, because the clock's own differs between two runs a second apart and `service-verify` compares whole files. Every snapshot from that step on carries the same fixed number, and the Rust replay fixes its own clock to it.

The agent is parsed with `UUID.TryParse` on all three: a braced agent is Failure, and an uppercase or a leading-space agent finds the same list. The suite asks about that twice, once against an empty table at its head and once after the first mute is stored.

The replay compares each reply byte for byte on SQLite and MySQL, where the row order is rowid and primary-key order and the seed steps fix both. On PostgreSQL it compares the decoded lines of the `result` sorted, because that backend reads its heap and where a row lands there depends on the space the runs before it left; `MuteListRequest` appends one line per row in the order `Get` returned them, none of the three mute-list queries has an `ORDER BY`, and on that backend the line order is therefore not part of what the pin promises. Even there every line is compared exactly, the `result` element and the rest of the document are compared byte for byte, and every table snapshot is read with an `ORDER BY`. The recorded MySQL and PostgreSQL lists reach two lines while SQLite's `PRIMARY KEY(AgentID)` leaves its widest at one, so the sort is not inert where it runs.

`cargo xtask mutelist service-verify` checks the bytes and the rows and skips a backend whose ADO string is unset; `cargo xtask mutelist service-generate` rewrites them. The replay is [crates/ferroan-services/tests/mutelist_service.rs](../../crates/ferroan-services/tests/mutelist_service.rs) and the oracle is [tools/friends-oracle](../../tools/friends-oracle/README.md).
