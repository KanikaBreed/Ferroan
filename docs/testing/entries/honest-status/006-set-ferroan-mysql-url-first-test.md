Set `FERROAN_MYSQL_URL` for the first test. It clears the two XAsset tables.
For the second, set `FERROAN_XASSET_LIMITED_MYSQL_URL` to a login with SELECT
on migrations, SELECT/INSERT/DELETE on XAssetsMeta (metadata replacement)
and SELECT/INSERT on XAssetsData. The test requires a denied data UPDATE,
stores and reads fresh bytes, then holds one writer's commit until the other
connection reaches its insert. It reads back both ids and counts the data
rows for that hash. The [Pin10 oracle response](../../../../fixtures/asset/pin10-xasset-race.json)
records the corresponding C# result. The MySQL live HTTP report names TB58
separately from its texture and inventory comparisons.
