# Instant-message fixtures

`cases.json` is the input. `tools/instant-message-oracle` runs on .NET 10.0.14
with culture `en-US` and writes `digest.json` and `literals.json`. The digest
is the SHA-256 of one canonical line per case. Wire fields use `Guid`,
`Convert.ToBase64String` and `float.ToString`. Inbound positions use the pin's
`(uint)Convert.ToInt32` then `float`. Routing follows `MessageTransferModule`
at Tranquillity `41f18f983bb2bfc82e033fed410d361ba57d5aa4` with scenes, presence
and the XML-RPC transport supplied by the case. Privilege uses `IPAddress.IsLoopback`
and `MapToIPv4`, the same normalization as `ControlPlaneAccess.NormalizeAddress`.
The module class itself is not executed.

Regenerate from the repository root:

```sh
dotnet run --project tools/instant-message-oracle -- \
  fixtures/instant-message/cases.json \
  fixtures/instant-message/digest.json \
  fixtures/instant-message/literals.json
```

`position_bits` `1325400064` is the float made from `uint` `4294967295`.
The oracle checks `InstantMessageDialog.MessageFromObject` is 19,
`MessageFromAgent` is 0 and `GodLikeRequestTeleport` is 25.
