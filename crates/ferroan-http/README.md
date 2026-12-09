# ferroan-http

Robust form bodies, `<ServerResponse>` documents and LLSD over HTTP.

`src/query.rs` and `src/xml.rs` follow Tranquillity `Source/OpenSim.Server.Base/ServerUtils.cs` at `713857f10b8e91a639a967d4354a4682b080793c`:

- `ParseQueryString` and `BuildQueryString`
- `BuildXmlResponse` and `ParseXmlResponse`

The comparisons are `fixtures/http`, written by `cargo xtask http` calling that C#. `ServerUtils.cs` is not copied. Percent-encoding is what `HttpUtility.UrlEncode` / `UrlDecode` do when those methods call them: UTF-8, space as `+`, lowercase hex, and the safe set `!()*-.0-9A-Z_a-z`. Nested maps in a query string are compact JSON, which is what LitJson writes.

## Overview

Robust form bodies, `<ServerResponse>` XML and LLSD over HTTP, on axum and reqwest. A form call follows `MakeRequest` (non-2xx is an error) or `MakePostRequest` (the body is parsed either way). `accepted_nodelay` sets `TCP_NODELAY` on every accepted socket, matching `HttpListener.cs`. reqwest keeps its default `tcp_nodelay(true)`, matching `OutboundUrlFilter`.

## Control-plane access

`control_plane::ControlPlaneAccess` ports `Source/OpenSim.Server.Handlers/Base/ControlPlaneAccess.cs` (the general `Authorize` address policy; header and revision in the file). It moved here from `ferroan-region` (Q433) so the region, `ferroan-services` and `ferroan-robust` share one implementation. `from_config` reads both `ControlPlaneTrustedHosts` and `TrustedControlPlaneHosts` from `[Security]` and `[Network]`, plus `[Network] hostname`; `resolve` resolves names before listening; `allows` trusts loopback and the listed addresses and refreshes names on an untrusted call at most once a minute. `normalize_address` maps IPv4-mapped IPv6 to IPv4. The policy details are in the [region guide](../ferroan-region/README.md). The tests compare against `fixtures/pin3/trust.json`, which calls the C# class through the [Pin3 oracle](../../tools/pin3-oracle/README.md). Its bounds are `control.hosts`, `control.host-bytes` and `control.addresses` in [LIMITS.md](../../docs/LIMITS.md); over one, `from_config` or `resolve` returns `ControlPlaneError::Limit`.

## Limits

| Limit | Value | Tranquillity |
| --- | --- | --- |
| XML characters | 50_000_000 | `XmlReaderSettings.MaxCharactersInDocument` |
| XML depth | 64 | none; the reader recurses |
| Query bytes | 1 MiB | none |
| Fields in one map | 4096 | none |
| HTTP body | 50_000_000 bytes | the server's own buffering |

Over a limit, Ferroan returns `HttpError::Limit`. Tranquillity's XML parser returns an empty dictionary when the reader throws, including when the character cap is hit. A malformed document still becomes an empty map here, matching that swallow. Depth is the extra refusal: a 64-deep reply is not a document a connector sends.

`BuildQueryString` throws on a null value (`NullReferenceException`). `BuildXmlResponse` skips nulls and throws `ArgumentException` on an empty element name. Both are errors here.

## LLSD

Request bodies are classified the way `OSDParser.Deserialize(Stream)` classifies them, case-sensitive prefixes from libopenmetaverse `a3596616`: `<llsd>`, `<?xml`, `<? llsd/xml`, `<? llsd/notatio`, `<? llsd/binary`. The binary serializer writes `<?llsd/binary?>` with no space, which that stream check misses and then tries as JSON. Ferroan accepts both headers and decodes them with `ferroan-llsd`.

A body that matches none of those is JSON in Tranquillity. `ferroan-llsd` has no JSON codec, so the call returns `HttpError::Unsupported`. Response selection follows `BaseHttpServer.BuildLLSDResponse` for XML types and refuses `application/llsd+json` and `application/json` for the same reason. The fallback, and the usual Robust reply, is informal LLSD XML (`to_xml`).

## HTTP

`form_router` is an axum `POST` that reads a form body and writes `text/xml`. `post_form` and `post_llsd_xml` are the reqwest client. Ordinary CI compares the committed oracle fixtures in Rust tests; the [Linux live workflow](../../.github/workflows/live.yml) runs `cargo xtask http verify` and `cargo xtask http status-verify` against C# and exercises these helpers through the asset and region-login checks. Viewer-gate evidence belongs in [TASKS.md](../../TASKS.md).

`post_form` follows `SynchronousRestFormsRequester.MakePostRequest` at Tranquillity `858321883f5487a5d192d36ea9d7b90fa468310c`: the XML body is parsed whatever the HTTP status is. Callers that follow `MakeRequest` pass `FormOptions::checked`. A checked call returns `HttpError::Status` with the numeric code and does not read the body. The error text excludes the URL and the body. `WebUtil.cs` is not copied. The 36 cases under [fixtures/http-status](../../fixtures/http-status/README.md) record both policies.
