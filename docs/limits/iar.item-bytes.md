# `iar.item-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `iar.item-bytes` | 1 MiB | `crates/ferroan-scene/src/iar/load.rs` | hard | no | One `inventory/` member of an IAR load. `LoadItem` (437–488) receives the whole body and `UserInventoryItemSerializer.Deserialize` parses it into a full tree; the pin caps nothing and `iar.member-bytes` allows 1536 MiB. A pin item XML is a few hundred bytes, so 1 MiB loses no real archive. Ferroan refuses on the declared size before the body is read; a negative size is left for the read, which reports the pin's count text. `assets/` members carry no class cap: Q682 retains no asset body. Amended by Q686: an `assets/` member whose path ends `_object.xml` now carries `iar.object-bytes`, because that is the one member this load parses, rewrites and keeps a body of; the other twenty-one known extensions still carry no class cap and still rest on this row and `iar.member-bytes`. |
