# Agent preferences oracle

Runs Pin9 `AgentPreferencesService` and `POST /agentprefs` against SQLite, MySQL and PostgreSQL. `cargo xtask agentprefs service-generate` writes the fixtures. `cargo xtask agentprefs service-verify` checks them. `cargo xtask agentprefs cross` cross-reads the three plugins.

The SQLite file is temporary. MySQL and PostgreSQL use `FERROAN_AGENTPREFS_ADO_MYSQL` and `FERROAN_AGENTPREFS_ADO_POSTGRES`. Those strings are not printed. A store call reads one JSON object on stdin and writes one JSON object on stdout.
