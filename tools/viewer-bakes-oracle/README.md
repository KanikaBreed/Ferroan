# Viewer bakes oracle

`cargo xtask viewer-bakes generate` writes `fixtures/viewer-bakes/cases.json` from the pinned Tranquillity sources. `cargo xtask viewer-bakes verify` rebuilds that document and requires the same bytes.

The packets are `AgentWearablesUpdatePacket.ToBytes` and `AgentCachedTextureResponsePacket.ToBytes`, then `LLUDPServer.ZeroEncode` when the zerocoded flag is set, keeping the coded form only when it is not larger. The upload document is `LLSDHelpers.SerialiseLLSDReply` for `LLSDAssetUploadResponse` and `LLSDAssetUploadComplete`, plus an `AssetBase` built the way `BakedTextureUploader.process` builds one, and `IPAddress.Equals` for the uploader address. `ValidateBakedTextureCache` runs on a `SceneHelpers` scene. The command does not start a region. It builds a scratch copy of the pin. `FERROAN_REF` stays read-only.
