# Viewer bakes

`cases.json` is the pinned wearables datagram, the cached-texture datagram, the two `UploadBakedTexture` LLSD bodies, the `AssetBase` fields, `IPAddress.Equals`, and `ValidateBakedTextureCache` on `SceneHelpers`.

`cargo xtask viewer-bakes generate` writes it. `cargo xtask viewer-bakes verify` rebuilds it and requires the same bytes. The oracle calls those C# methods. It does not start a region. Rust tests replay the file.
