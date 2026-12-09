# Friends HTTP fixtures

Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` answers `POST /friends`, and these are the bytes it answered.

| File | Backend | `FriendsStore` version |
| --- | --- | --- |
| [service.json](service.json) | SQLite, a copy of [FriendsStore.db](../db/sqlite/FriendsStore.db) | 2 |
| [service-mysql.json](service-mysql.json) | MySQL 8.4 | 4 |
| [service-postgres.json](service-postgres.json) | PostgreSQL 16 | 3 |

Each file has 79 steps and the rows the run leaves behind: six on SQLite and PostgreSQL, five on MySQL. The first eight steps delete the eight ids this fixture owns, so a replay starts from the same table on a database another run left behind. The other 71 record the request — the form body, whether it carried `X-SecondLife-Shard`, the status, the content type and the reply as lowercase hex — and, where the step matters, the whole `Friends` table afterwards with every column cast to text. A seed step records its own statement, which quotes every column on PostgreSQL and leaves them plain on the other two.

The ids are `11111111-1111-4111-8111-111111111111` through `44444444-4444-4444-8444-444444444444`, a Hypergrid principal `11111111-1111-4111-8111-111111111111;http://grid.example/;Name`, two that carry a LIKE metacharacter, `44444444-4444-4444-8444-444444444444%junk` and `44444444-4444-4444-8444-444444444444_junk`, and a junk principal `not-a-uuid-at-all-junk-principal-head`, whose 37 characters begin with no uuid.

Where the three backends disagree, and the step that shows it:

- MySQL reads `getfriends_string` as a prefix with `%` and `_` escaped (TB47), so one id finds the pair, the Hypergrid row, and — for a `%` or `_` id — only the literal row. SQLite matches the text exactly and PostgreSQL parses the id as a uuid before it looks, so neither finds a Hypergrid row by a uuid and neither treats `%` or `_` as anything. "get the prefix as text", "get the percent prefix as text", "get the underscore prefix as text".
- MySQL's `Friends` primary key covers the first 36 characters of each column, and a Hypergrid principal shares those with the bare uuid it prefixes, so its `REPLACE` deletes that row (TB260). The snapshot after "store a hypergrid row" holds the Hypergrid row and no bare-uuid pair on MySQL, and both on the other two. That is why MySQL ends with one row fewer than the other two.
- `getfriends` builds each row's principal with `new UUID(text)` and answers Failure on a row whose text is not a uuid, while `getfriends_string` parses the first 36 characters and skips a row that is neither a uuid nor a Hypergrid id before it reads any column (TB46). A seeded `Flags` of `abc`, `99999999999`, `1,024` or the empty string makes `Convert.ToInt32` throw, so every read of that principal answers Failure — on SQLite and PostgreSQL, whose `A`→`C` row survives the Hypergrid store, and not on MySQL, where that row is gone. The junk row shows the skip's ordering: its `Flags` is `abc` too, and "store a junk principal" with "get the junk principal as text" answer Success and the empty list on all three backends, because the pin never reads the column of a row it skipped. SQLite and MySQL return the row to the service to skip, and PostgreSQL's store finds nothing to skip; a port that reads the flags before the skip answers Failure on the first two.
- `Store` is a `replace into` on SQLite and MySQL and an `UPDATE` then an `INSERT` on PostgreSQL, so the seeded `Offered` of `1` is reset to `0` by the replace and kept by the update. The snapshots after "seed an offered row" and "store over the offered row" show both.
- `deletefriend_string` with a principal that is not a uuid runs on SQLite and MySQL and answers Success; PostgreSQL refuses it and answers Failure.
- A principal written as 32 hex finds the row through `getfriends` on all three, because the store binds the parsed id's canonical text, but only PostgreSQL finds it through `getfriends_string`. "get a 32 hex principal as text".
- The shard-header step answers 403 `text/plain` with an empty body on all three, and an empty body answers Failure.

One rule is the same on all three and the fixture still pins it, because the port reimplements it: a braced, uppercase, 32-hex, leading-space or trailing-space principal goes through `UUID.TryParse`. The suite asks about it twice, once against the empty table at its head, where every spelling answers the empty list whatever the parser does, and once after the first two pairs are stored, where only the braced spelling finds nothing.

Three more are the same on all three, and each is a decision the port makes on its own, so the fixture records it:

- `ServerUtils.ParseQueryString` keeps the first value of a repeated key, so "principal repeated" names `B` twice and answers `B`'s pair and not `C`'s. A `name[]` key instead builds a `List<string>`, and the handler reads it as the list's own `ToString`. That text is not a uuid, so "principal as a list" answers the empty list rather than Failure, and "principal as a list, as text" sends it to the store as a principal, which finds nothing.
- A group separator in `Flags` is not a number to `Convert.ToInt32` under either culture, so "get a grouped flag" and "get a grouped flag as text" answer Failure like `abc` does. The reply cannot show which exception the pin threw.
- A delete with no `FRIEND` key deletes on the empty string, which no row holds, and all three plugins return true without looking at the row count. "delete with no friend" and "delete with no friend, as text" answer Success and leave the table alone.

The replay compares each reply byte for byte on SQLite and MySQL, where the row order is rowid and primary-key order and the seed steps fix both. On PostgreSQL it compares the `friend<i>` element bodies sorted, because that backend reads its heap and where a row lands there depends on the space the runs before it left; none of the pin's three friends queries has an `ORDER BY`, so on that backend the row order is not part of what the pin promises. Even there every row is compared exactly, the indices are checked to run 0, 1, … in document order, which `PackageFriends` fixes by numbering them as it writes them, the status, content type and the rest of the document are compared byte for byte, and every table snapshot is read with an `ORDER BY`.

`cargo xtask friends service-verify` checks the bytes and the rows and skips a backend whose ADO string is unset; `cargo xtask friends service-generate` rewrites them. The replay is [crates/ferroan-services/tests/friends_service.rs](../../crates/ferroan-services/tests/friends_service.rs) and the oracle is [tools/friends-oracle](../../tools/friends-oracle/README.md).
