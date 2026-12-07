# ferroan-log

Logging hooks for `ferroan-region` and `ferroan-robust`.

Stdout and stderr are always on, so a container's logging driver can take them as they are. `LOGDIR` adds a UTC daily file. `LogFormat = json` writes one JSON object per line. `[Monitoring] OtlpEndpoint` exports OTLP/HTTP JSON. `[Network] ConsoleUser` turns on Tranquillity's remote console. Nothing is exported, and the console is not served, unless those settings are present.

Warning and error lines, redacted, also go into the recent-event ring of [`ferroan-diag`](../ferroan-diag/README.md); limit hits and handled errors are written there by that crate.
