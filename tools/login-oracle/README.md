# Login oracle

`cargo xtask login generate` writes the C# side of `fixtures/login`, and `cargo xtask login verify` rebuilds it and requires the same bytes. Both build a scratch copy of the Tranquillity pin (`OpenSim-Tranquillity` in [REFERENCES.md](../../docs/REFERENCES.md)); `FERROAN_REF` stays read-only.

The tool references the pinned `OpenSim.Server.Handlers` and `OpenSim.Services.LLLoginService` projects and the `Library/xmlrpc.dll` the region and grid servers compile against. It does not copy those sources into Ferroan and it does not start a server.

- `request.xml` is the bot's login call for a fixed test account. The ferroan-bot tests write it when `FERROAN_BLESS_LOGIN=1` is set and otherwise require the same bytes. The oracle reads it with `XmlRpcRequestDeserializer`, adds the three parameters `BaseHttpServer.HandleXmlRpcRequests` adds, and calls the real `LLLoginHandlers.HandleXMLRPCLogin` with a login service that records its arguments. `request.json` holds the CLR type and value of every member and what the handler passed to `ILoginService.Login`.
- `reply-refused.xml` is that handler's reply, `LLFailedLoginResponse.UserProblem`.
- `reply-success.xml` is a default `LLLoginResponse` with fixed identities, a 512 by 256 region, one inventory root and one skeleton folder, through `ToHashtable`. `seconds_since_epoch`, the one wall-clock member, is fixed.
- `reply-fault.xml` is the fault `BaseHttpServer` writes when a registered method throws. `xmlrpc.dll` writes it as a plain parameter, not a `<fault>` element (TB256).

Every reply is serialized as `BaseHttpServer` serializes it: `XmlRpcResponseSerializer` on an unformatted `XmlTextWriter` with UTF-8 and no byte-order mark. Struct members are written in ordinal key order: a `Hashtable` of strings enumerates in a per-process order because .NET randomizes string hashes, so the live server's member order is not fixed either.
