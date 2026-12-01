# Outbound script HTTP fixtures

`digest.json` is the SHA-256 of the canonical lines for `cases.json`. The oracle is `tools/script-http-oracle`. It calls `LukeSkywalker.IPNetwork` from the pinned Library, and `System.Uri`, `System.Net.Http`, and the runtime float and integer conversions, on .NET 10.0.14. The module class itself is not executed. It is not part of `cargo xtask check`.

`IPNETWORK_DLL` is the pin file `Library/LukeSkywalker.IPNetwork.dll`.

```
dotnet run --project tools/script-http-oracle -p:IPNETWORK_DLL="$IPNETWORK_DLL" -- fixtures/script-http/cases.json fixtures/script-http/digest.json fixtures/script-http/literals.json
```
