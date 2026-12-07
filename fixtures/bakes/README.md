# Bakes capture

`bakes.json` is built from one `cargo xtask live run bakes grid --physics basicphysics` at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (run `27424-3479391`), on a scratch build with the capture patch. A second run (`27424-3484202`) wrote the same bytes. The run printed `bakes: pass (6 wearables at serial 0, 6 cached replies, cap GET 404, offer 200, upload 200, second upload 200, the bake fetched back)`. Only the document is stored. The raw captures are not.

The harness owner (`ESTATE_OWNER` in `xtask/src/live.rs`, a test account on the local test grid) logs in with `UploadBakedTexture` added to the seed request (`tools/bot/src/scenario/bakes.rs`), then:

1. `AgentWearablesRequest`. C# answers with `AgentWearablesUpdate` after `Client_OnRequestWearables`'s four-second sleep: the six default wearables Robust gave the new account, serial 0, reliable and zero-coded.
2. `AgentCachedTexture`, serial 1, for texture indices 8, 9, 10, 11, 19 and 20, with an unknown cache id on 8. `HandleAgentTextureCached` answers six nil textures at those indices, reliable and zero-coded.
3. A GET on the cap: 404 with no body, from the cap's own handler.
4. A POST of `<llsd><map /></llsd>` to the cap: the offer, 200, with the uploader URL on the host the offer was posted to.
5. A POST of the harness texture to the uploader: the completion, 200. `process` caches the bytes as a temporary local asset.
6. The same POST again: the uploader is gone, and `BaseHttpServer`'s no-handler path answers 200 with no body.
7. `GetTexture` for the new asset id: 200, `image/x-j2c`, the uploaded bytes. The region's asset cache serves the bake, so it never reaches the asset service.

Every datagram is re-encoded before an id is replaced. The account becomes `…0064`, the session `…00c8`, and each wearable item id `…1000` plus its order of first appearance: account creation copies the default outfit into new inventory items, so the item ids differ per run. The asset ids are the library defaults and stay. HTTP replies keep their status, lower-cased content type and body. The uploader URL becomes `http://REGION/UPLOADER-BK` after the harness checks it names the posted host and ends in `/<uuid>-BK`. The new asset id becomes `…ba4e`. The uploaded and fetched bodies are compared by SHA-256. No name, password, session id or address is in the file.

`cargo xtask live run bakes grid --region ferroan` builds the same document from the Ferroan run and requires it to equal this file (`xtask/src/bakes_capture.rs`). The second POST's status and type are the one exception: both sides must answer with no body, and the line after the match prints both answers (`docs/found/Q51.md`).

To record it again, under the live lock with a free port base:

```
UseSharedCompilation=false FERROAN_LIVE_PORT_BASE=27424 cargo xtask live run bakes grid --physics basicphysics
cp .scratch/live/runs/<base>-<pid>/grid/bakes/bakes.json fixtures/bakes/bakes.json
```

Read the file before committing it.
