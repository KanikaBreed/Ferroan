For the MySQL XAsset race (R18), run the following against a disposable
MySQL 8.4 or MariaDB 11.8 database with the pinned XAssetStore migrations.
Use the engine's default REPEATABLE READ isolation. MariaDB 11.8 also
defaults to `innodb_snapshot_isolation=ON`.
