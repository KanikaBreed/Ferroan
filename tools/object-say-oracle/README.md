# Object say oracle

Reads Phlox `CapUtf8Bytes` and `MaxChatBytes`, `ChatTypeEnum.Say`, and the libopenmetaverse `ChatSourceType.Object` and `ChatAudibleLevel.Fully` at the pins in [REFERENCES.md](../../docs/REFERENCES.md). It compiles the extracted cut and writes the short fixture under `fixtures/object-say`. It does not build Phlox or libopenmetaverse. It is not part of `cargo xtask check`.
