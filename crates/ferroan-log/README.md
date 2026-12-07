# ferroan-log

Logging hooks for `ferroan-region` and `ferroan-robust`.

Stdout and stderr are always on, so a container's logging driver can take them as they are. `LOGDIR` adds a UTC daily file. `LogFormat = json` writes one JSON object per line. `[Monitoring] OtlpEndpoint` exports OTLP/HTTP JSON. `[Network] ConsoleUser` turns on Tranquillity's remote console. Nothing is exported, and the console is not served, unless those settings are present.

Warning and error lines, redacted, also go into the recent-event ring of [`ferroan-diag`](../ferroan-diag/README.md); limit hits and handled errors are written there by that crate.

## Limits

A host name in `OtlpEndpoint` is looked up for at most 2 seconds on one shared resolver thread (`otlp.dns`, `otlp.lookups`). A host longer than 253 bytes is refused (`otlp.host-bytes`); one final root dot is not counted. The whitespace-trimmed URL, trailing slashes included, is at most 2048 bytes (`otlp.endpoint-bytes`). A literal address is not looked up. A bracketed host must be an IPv6 address, with an optional zone: `[fe80::1%2]` is scope 2, and `[fe80::1%eth0]` is mapped by the resolver. The Host header leaves the zone out. The export queue holds 256 records (`otlp.queue`).

A formatted record past 16384 bytes is not built (`log.record-bytes`). Plain text is replaced with `[omitted]`. A JSON line stays one object whose message is `[omitted]`. Each JSON member value is redacted before it is encoded, and the encoded line is not redacted again. A member named `password`, `pass`, `consolepass` or one of the compound password settings Pin9 reads (`HttpAuthPassword`, `DefaultEstateOwnerPassword`, `ManagedStatsRemoteFetchPassword`, the certificate passwords), alone or after `_`, `.` or `-`, has its whole value replaced; other members (`compass`, `bypass`, the packet counts `ParcelBuyPass` and `ChatPass`) keep their values after the usual secret, query and capability scrubbing. See [LIMITS.md](../../docs/LIMITS.md) and the found note [Q398](../../docs/found/Q398.md).
