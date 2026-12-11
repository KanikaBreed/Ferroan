# Estate and Experience oracle

Runs the Pin10 `EstateServerGetHandler`, `EstateServerPostHandler` and `ExperienceServerPostHandler` on a loopback `BaseHttpServer` and records each reply. `cargo xtask estate service-generate` and `cargo xtask experience service-generate` write the fixtures; the `service-verify` forms check them.

The estate run uses a temporary copy of `fixtures/db/sqlite/EstateStore.db`, and MySQL and PostgreSQL through `FERROAN_ESTATE_ADO_MYSQL` and `FERROAN_ESTATE_ADO_POSTGRES`. The Experience run uses MySQL through `FERROAN_EXPERIENCE_ADO_MYSQL`. The C# store constructors run the pinned migrations, and the oracle empties the tables before a run. Connection strings are not printed, and an error message is cut at the first `password`.
