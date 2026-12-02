# Estate store oracle

A .NET 10 console program that migrates an estate store, stores one estate and reads it back through the pinned `IEstateDataStore`. Rust compares that load with its own read, then writes the estate and asks the pin to read it again. The program is a C# exception in [D13](../../docs/DECISIONS.md): it has to run Tranquillity's own types. Nothing from that checkout is copied into this repository.

`cargo xtask estate cross` builds it against a task-owned clone of the pin. It migrates a scratch SQLite file and throwaway MySQL 8.4 and PostgreSQL 16 databases, stores estate 120, and checks that Ferroan reads the same estate the pin loaded. Ferroan then writes a decoy. `sqlite-dump`, `mysql-dump` and `postgres-dump` read that store and write the same JSON as the load commands, without the canonical check. Ferroan writes that estate again, and the pin's next load matches the first. The MySQL container is `ferroan-estate-mysql-<base>` on `127.0.0.1:<base>`. The PostgreSQL container is `ferroan-estate-postgres-<base>` on `127.0.0.1:<base plus 1>`. `<base>` is `FERROAN_LIVE_PORT_BASE` when that value is a port at or above 1024, a multiple of 32, and with room for the next port. The shared harness refuses any other value (`live.port-base`). Otherwise the base is a port taken from the process id. The command removes both containers. Build products go under `.scratch/estate-oracle/`, not into the reference checkout.

Run it under the shared live lock with a free port base and `UseSharedCompilation=false`. The command needs the .NET SDK, the pin checkout and Docker. It does not start a server or the live harness. Ordinary tests do not start the oracle or Docker.

```sh
cargo xtask estate cross
```

`sqlite-migrate <db>`, `mysql-migrate <ado>` and `postgres-migrate <ado>` open the store so the pin runs its `EstateStore` migrations. `sqlite-store`, `mysql-store` and `postgres-store` create estate 120, fill it and link one region. `sqlite-load <db> <region-uuid> <pin>`, and the MySQL and PostgreSQL load commands, write one JSON object to stdout. The sun fields are the private fields: the public setters force them off. A load whose sun fields are not the stored values fails the command. `sqlite-dump`, `mysql-dump` and `postgres-dump` write that same JSON and do not apply the canonical check.
