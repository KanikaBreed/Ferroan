# Viewer bakes

`cases.json` is the datagram from `LLClientView.SendWearables`, the datagram from `HandleAgentTextureCached`, the two `UploadBakedTexture` LLSD bodies, the `AssetBase` fields, `IPAddress.Equals`, the empty-body status from `SimpleBinaryHandler.Handle`, and `ValidateBakedTextureCache` on `SceneHelpers`.

`cargo xtask viewer-bakes generate` writes it. `cargo xtask viewer-bakes verify` rebuilds it and requires the same bytes. The oracle calls those C# methods. It does not start a region. Rust tests replay the file.
