# C# login evidence

The login wire evidence from Tranquillity at the `OpenSim-Tranquillity` pin in [REFERENCES.md](../../docs/REFERENCES.md). `request.xml` is the bot's own call, written by the ferroan-bot tests (`FERROAN_BLESS_LOGIN=1 cargo test -p ferroan-bot`). It is the oracle's input, not evidence: the tests check its member values against what the pinned handler read (`request.json`) and against the `mac`, `id0` and `viewer` that Tranquillity's CreateAgent recorded in [`fixtures/region-login/exchanges.json`](../region-login/exchanges.json). Every other file is written by the C# [login oracle](../../tools/login-oracle/README.md):

```sh
cargo xtask login generate
cargo xtask login verify
```

Thirty-six of the files are the Q36a recordings. The six the bot lane left (`README.md`, `request.xml`, `request.json`, `reply-refused.xml`, `reply-success.xml`, `reply-fault.xml`) are unchanged, and `reply-refused.xml` is byte-identical to `failed-user-problem.xml` — the same recording under two names, which the Rust tests assert so the two cannot drift.

- The eight `LLFailedLoginResponse` statics, each through both serializations: `failed-{user-problem,grid-problem,inventory-problem,dead-region-problem,login-blocked-problem,unverified-account-problem,already-logged-in-problem,internal-error}.{xml,llsd}` — `.xml` through `ToHashtable` over the response serializer, `.llsd` through `ToOSDMap` over the informal LLSD serialization.
- The two handler failures the dispatch modes answer differently: `failed-credentials-xmlrpc.xml` (`FailedXMLRPCResponse`'s text) and `failed-credentials-llsd.llsd` (`FailedOSDResponse`'s text), both from the real handler over a request without `first`.
- The faults `BaseHttpServer` writes around the handlers: `fault-login-bad-param.xml` and `fault-login-no-params.xml` (the handler's `(Hashtable)` cast on its first parameter, recorded with a string parameter and with a call whose appended endpoint reaches the cast instead), `fault-method-not-found.xml` (the `-32601` not-found fault), and `set_login_level`'s seven parse outcomes — `fault-set-login-level.xml` (junk), `fault-set-login-level-overflow.xml`, `fault-set-login-level-groups.xml` (a group separator is a `FormatException`, not a thousand), `fault-set-login-level-padded.xml` (the runtime quotes the string it was given, spaces and all), `fault-set-login-level-nbsp.xml` (U+00A0 is not white to the parser, and the quote carries it), `fault-set-login-level-escapes.xml` (the writer's own escapes: a level carrying the entities, a tab, the carriage return, a line feed and a vertical tab faults with all of them quoted, and the serializer writes the entities, raw CR/TAB/LF and `&#xB;` for the control) and `reply-set-login-level-blank.xml` (the whitespace-only level deserializes to `null`, so the handler's null check answers the failure hash instead of any fault).
- The successful `set_login_level` reply: `reply-set-login-level.xml` — the handler wrapping the recording service's `Hashtable { success = true }` (the real service's success value at `LLLoginService.cs` 350) through `XmlRpcResponseSerializer`, pinning the wire's `<boolean>1</boolean>` spelling.
- The deserializer's CLR mapping, member by member: `request-types.xml` (fifteen members) and `request-types.json` (each member's CLR type and value — `empty`, `sp` and `bareempty` are `null`, `pad` keeps its text and spaces, `dt` is the recorded `Date`).
- The address rule over eight recorded cases: `request-addresses.json`.
- The credential rule over fifteen: `request-credentials.json`, including the web-key cases (`web-key-empty` fails the rule because the deserializer's null is the missing member's equal) and the `start-blank` `NullReferenceException` fault.
- The LLSD login form: `request-llsd.xml` (the request body), `request-llsd.json` (what the real `HandleLLSDLogin` passed to `Login`, its `missing_key` drive, and the non-map shape) and `reply-llsd.xml` (the handler's reply for the main drive, byte-identical to `failed-user-problem.llsd` because the recording service answers `UserProblem`).

The identities are fixed test values. No live grid or real account is involved.
