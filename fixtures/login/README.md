# C# login evidence

XML-RPC `login_to_simulator` bodies from Tranquillity at the `OpenSim-Tranquillity` pin in [REFERENCES.md](../../docs/REFERENCES.md). `request.xml` is the bot's own call, written by the ferroan-bot tests (`FERROAN_BLESS_LOGIN=1 cargo test -p ferroan-bot`). It is the oracle's input, not evidence: the tests check its member values against what the pinned handler read (`request.json`) and against the `mac`, `id0` and `viewer` that Tranquillity's CreateAgent recorded in [`fixtures/region-login/exchanges.json`](../region-login/exchanges.json). Every other file is written by the C# [login oracle](../../tools/login-oracle/README.md):

```sh
cargo xtask login generate
cargo xtask login verify
```

The identities are fixed test values. No live grid or real account is involved.
