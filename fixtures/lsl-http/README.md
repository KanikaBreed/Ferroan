# Inbound URL fixtures

`cases.json` is the input. `digest.json` and `literals.json` are written by `tools/lsl-http-oracle` on .NET 10.0.14 with culture `en-US`. The oracle calls `System.Uri`, `System.Web.HttpUtility`, `System.Net.IPAddress`, and `string.Format` for the path, the query, the HTML body, the remote address, and the six-decimal vectors. Query names use `HttpUtility.ParseQueryString`, so `𐐀` groups with `𐐨` and `I` stays apart from `ı`. The region module is transcribed from `UrlModule.cs` at Tranquillity `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. No socket is opened.

Regenerate from the worktree:

```sh
dotnet run --project tools/lsl-http-oracle -- fixtures/lsl-http/cases.json fixtures/lsl-http/digest.json fixtures/lsl-http/literals.json
```
