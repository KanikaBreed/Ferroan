-- Applied to a copy of objects.db for objects-unreadable-root.json.
-- Only the `link-restore` linkset is kept, so the dump stays small. Its root
-- cannot be built (a null pseudo-CRC). `child-two` is given a pseudo-CRC so
-- it can be built, and keeps the root's group id as stored. `child-three`
-- names that group id in upper case only. Pin10 keeps an unreadable root by
-- its stored text, so `child-three` (the first group text in table order)
-- misses it and is made the root of a linkset registered under the parsed
-- group id. `child-two` then finds that linkset by id before the
-- unreadable-root test, and joins it as link 2.
DELETE FROM prims
WHERE SceneGroupID <> (SELECT UUID FROM prims WHERE Name = 'link-restore');
UPDATE prims SET pseudocrc = NULL WHERE Name = 'link-restore';
UPDATE prims SET pseudocrc = 0 WHERE Name = 'child-two';
UPDATE prims SET SceneGroupID = upper(SceneGroupID) WHERE Name = 'child-three';
