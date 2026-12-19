// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Stable limit ids. `docs/LIMITS.md` must list every one, and `cargo xtask
//! check` fails when a const here is missing from that file or from a call site.

pub const AVATAR_ROWS: &str = "avatar.rows";
pub const AVATAR_ROW_BYTES: &str = "avatar.row-bytes";
pub const BAKES_BYTES: &str = "bakes.bytes";
pub const BAKES_ID_BYTES: &str = "bakes.id-bytes";
pub const BAKES_UPLOAD_BYTES: &str = "bakes.upload-bytes";
pub const BAKES_LOCAL_ASSETS: &str = "bakes.local-assets";
pub const HTTP_POST_BODY: &str = "http.post-body";
pub const HTTP_ASSET_BODY: &str = "http.asset-body";
pub const HTTP_XML_CHARS: &str = "http.xml-chars";
pub const HTTP_XML_DEPTH: &str = "http.xml-depth";
pub const HTTP_QUERY_BYTES: &str = "http.query-bytes";
pub const HTTP_FIELDS: &str = "http.fields";
pub const HTTP_LIST_ITEMS: &str = "http.list-items";
pub const HTTP_BUILT_BYTES: &str = "http.built-bytes";
pub const HTTP_RESPONSE_BODY: &str = "http.response-bytes";
pub const INVENTORY_FETCH_FOLDERS: &str = "inventory.fetch-folders";
pub const INVENTORY_FETCH_ITEMS: &str = "inventory.fetch-items";
pub const INVENTORY_FETCH_LLSD: &str = "inventory.fetch-llsd";
pub const INVENTORY_REPLY: &str = "inventory.reply";
pub const INVENTORY_ROWS: &str = "inventory.rows";
pub const INVENTORY_ROW_BYTES: &str = "inventory.row-bytes";
pub const INVENTORY_FIELDS: &str = "inventory.fields";
pub const INVENTORY_MULTI_IDS: &str = "inventory.multi-ids";
pub const INVENTORY_REPLY_ROWS: &str = "inventory.reply-rows";
pub const INVENTORY_CONTENT_ROWS: &str = "inventory.content-rows";
pub const INVENTORY_PARENT_WALK: &str = "inventory.parent-walk";
pub const INVENTORY_PURGE_DEPTH: &str = "inventory.purge-depth";
/// A given copy's name or description in the bulk-update element's text
/// (`inventory.give-element-text`).
pub const INVENTORY_GIVE_ELEMENT_TEXT: &str = "inventory.give-element-text";
pub const REGION_DISPATCH: &str = "region.dispatch";
pub const REGION_DISPATCH_CHILDREN: &str = "region.dispatch-children";
pub const REGION_OVERLAPPING_LOGINS: &str = "region.overlapping-logins";
/// One circuit's queued movement-complete events for the region's Hypergrid
/// arrival listener, past whose depth a fired event drops with this readout
/// (`crates/ferroan-client/src/circuit.rs` fires, `crates/ferroan-region`
/// arms and drains).
pub const REGION_MOVEMENT_LISTENER: &str = "region.movement-listener";
pub const UDP_CIRCUIT_INBOX: &str = "udp.circuit-inbox";
pub const UDP_PENDING_LOGINS: &str = "udp.pending-logins";
pub const UDP_PENDING_LOGIN_BURST: &str = "udp.pending-login-burst";
pub const UDP_DATAGRAM: &str = "udp.datagram";
pub const UDP_ZERO_EXPANSION: &str = "udp.zero-expansion";
pub const UDP_PENDING_TELEPORTS: &str = "udp.pending-teleports";
pub const UDP_DEREZ_TRANSACTIONS: &str = "udp.derez-transactions";
pub const UDP_IMAGE_SEQUENCES: &str = "udp.image-sequences";
pub const UDP_WEARABLES_PENDING: &str = "udp.wearables-pending";
/// Queued world-map block requests for one agent (`WorldMapModule.cs` 975).
pub const UDP_MAP_BLOCK_QUEUE: &str = "udp.map-block-queue";
/// A world-map block request dropped for an agent inside its 30 second spam
/// block (`WorldMapModule.cs` 901 and 979).
pub const UDP_MAP_BLOCK_SPAM: &str = "udp.map-block-spam";
/// Queued map name searches for the region (`MapSearchModule.cs` 96-163). The
/// pin has no queue: the handler runs on the client's own thread and its grid
/// call blocks that thread. Ferroan's grid call runs on the region's name
/// worker, and this bound is what keeps a slow grid from growing its queue
/// without end.
pub const UDP_MAP_NAME_QUEUE: &str = "udp.map-name-queue";
pub const UDP_UNACKED: &str = "udp.unacked";
pub const UDP_RETRIES: &str = "udp.retries";
pub const CLIENT_CHAT_QUEUE: &str = "client.chat-queue";
pub const CLIENT_GROUP_UPDATES: &str = "client.group-updates";
/// A server-initiated teleport command dropped for an agent whose circuit
/// seat queue is full (Q482c). The pin's `EntityTransferModule.Teleport` and
/// `TeleportHome` run synchronously and have no queue; Ferroan's frame-to-
/// circuit seat does, and `SetInTransit`'s per-agent refusal is its nearest
/// bound.
pub const CLIENT_SERVER_TELEPORT_QUEUE: &str = "client.server-teleport-queue";
/// A server-initiated teleport command dropped for an agent whose circuit
/// already runs its sixteen home reads in flight (Q482c). A command drained
/// into a read leaves the seat queue while the read runs, so the queue's
/// bound does not bound the reads; this is the concurrent-read bound, the
/// `client.group-updates` shape. The pin runs `TeleportHome` synchronously
/// and has no matching cap.
pub const CLIENT_SERVER_TELEPORT_HOME_READS: &str = "client.server-teleport-home-reads";
pub const EVENT_BYTES: &str = "event.bytes";
pub const EVENT_QUEUE: &str = "event.queue";
pub const EVENT_QUEUE_BYTES: &str = "event.queue-bytes";
pub const CONTROL_HOSTS: &str = "control.hosts";
pub const CONTROL_HOST_BYTES: &str = "control.host-bytes";
pub const CONTROL_ADDRESSES: &str = "control.addresses";
pub const TIMER_MILLISECONDS: &str = "timer.milliseconds";
pub const TIMER_SECONDS: &str = "timer.seconds";
pub const LIBRARY_FILES: &str = "library.files";
pub const LIBRARY_FILE_BYTES: &str = "library.file-bytes";
pub const LIBRARY_TOTAL_BYTES: &str = "library.total-bytes";
pub const LIBRARY_ENTITIES: &str = "library.entities";
pub const LIBRARY_ENTITY_DEPTH: &str = "library.entity-depth";
pub const LIBRARY_ENTITY_BYTES: &str = "library.entity-bytes";
pub const LIBRARY_ELEMENT_DEPTH: &str = "library.element-depth";
pub const LIBRARY_ELEMENT_ATTRS: &str = "library.element-attrs";
pub const LIBRARY_NS_DECLS: &str = "library.ns-decls";
pub const OAR_MEMBERS: &str = "oar.members";
pub const OAR_MEMBER_BYTES: &str = "oar.member-bytes";
pub const OAR_ASSET_BYTES: &str = "oar.asset-bytes";
pub const OAR_XML_DEPTH: &str = "oar.xml-depth";
pub const OAR_PATH_BYTES: &str = "oar.path-bytes";
pub const OAR_CONTROL_BYTES: &str = "oar.control-bytes";
pub const OAR_OBJECT_BYTES: &str = "oar.object-bytes";
pub const OAR_TERRAIN_BYTES: &str = "oar.terrain-bytes";
pub const OAR_TERRAIN_MEMBER: &str = "oar.terrain-member";
pub const OAR_SETTINGS_BYTES: &str = "oar.settings-bytes";
pub const OAR_LANDDATA_BYTES: &str = "oar.landdata-bytes";
pub const OAR_SAVE_MEMBERS: &str = "oar.save-members";
pub const OAR_SAVE_PATH_BYTES: &str = "oar.save-path-bytes";
pub const OAR_SAVE_MEMBER_BYTES: &str = "oar.save-member-bytes";
pub const OAR_SAVE_CONTROL_BYTES: &str = "oar.save-control-bytes";
pub const OAR_SAVE_ASSET_MEMBERS: &str = "oar.save-asset-members";
pub const OAR_SAVE_ASSET_BYTES: &str = "oar.save-asset-bytes";
pub const OAR_SAVE_BYTES: &str = "oar.save-bytes";
pub const IAR_MEMBERS: &str = "iar.members";
pub const IAR_MEMBER_BYTES: &str = "iar.member-bytes";
pub const IAR_PATH_BYTES: &str = "iar.path-bytes";
pub const IAR_LOAD_FOLDERS: &str = "iar.load-folders";
pub const IAR_LOAD_ITEMS: &str = "iar.load-items";
pub const IAR_OSPA_NOTICE_BYTES: &str = "iar.ospa-notice-bytes";
/// One `archive.xml` control file of an IAR load.
pub const IAR_CONTROL_BYTES: &str = "iar.control-bytes";
/// One `inventory/` member of an IAR load.
pub const IAR_ITEM_BYTES: &str = "iar.item-bytes";
/// One `_object.xml` asset member of an IAR load, the member whose body the
/// load parses, rewrites and stores.
pub const IAR_OBJECT_BYTES: &str = "iar.object-bytes";
/// Elements in one trailing fragment of an IAR object asset's XML.
pub const IAR_XML_DEPTH: &str = "iar.xml-depth";
/// The deferred-link buffer one IAR load retains.
pub const IAR_LINK_BYTES: &str = "iar.link-bytes";
/// The bytes one `http` or `https` fetch of an IAR load path retains.
pub const IAR_FETCH_BYTES: &str = "iar.fetch-bytes";
/// The bytes one local file an IAR load path names retains.
pub const IAR_LOCAL_FILE_BYTES: &str = "iar.local-file-bytes";
/// The folders one client-update walk collects from the inventory service.
pub const IAR_WALK_FOLDERS: &str = "iar.walk-folders";
/// The items one client-update walk collects from the inventory service.
pub const IAR_WALK_ITEMS: &str = "iar.walk-items";
/// The members one IAR save writes.
pub const IAR_SAVE_MEMBERS: &str = "iar.save-members";
/// One IAR save member path.
pub const IAR_SAVE_PATH_BYTES: &str = "iar.save-path-bytes";
/// One IAR save member body.
pub const IAR_SAVE_MEMBER_BYTES: &str = "iar.save-member-bytes";
/// The `archive.xml` control file one IAR save writes.
pub const IAR_SAVE_CONTROL_BYTES: &str = "iar.save-control-bytes";
/// The folder directory members one IAR save walk writes.
pub const IAR_SAVE_FOLDERS: &str = "iar.save-folders";
/// The item members one IAR save walk writes.
pub const IAR_SAVE_ITEMS: &str = "iar.save-items";
/// The member bodies and paths one IAR save's report retains.
pub const IAR_SAVE_RETAINED_BYTES: &str = "iar.save-retained-bytes";
pub const ASSET_REMOTE_BODY: &str = "asset.remote-body";
pub const ASSET_XML_DEPTH: &str = "asset.xml-depth";
pub const ASSET_XML_ELEMENTS: &str = "asset.xml-elements";
pub const ASSET_XML_NAME: &str = "asset.xml-name";
pub const ASSET_METADATA_ROWS: &str = "asset.metadata-rows";
pub const ASSET_LOADER_FILES: &str = "asset.loader-files";
pub const ASSET_LOADER_FILE_BYTES: &str = "asset.loader-file-bytes";
pub const ASSET_LOADER_TOTAL_BYTES: &str = "asset.loader-total-bytes";
pub const ASSET_FSASSETS_SPOOL_PASS: &str = "asset.fsassets-spool-pass";
pub const ASSET_FSASSETS_IMPORT_ROW: &str = "asset.fsassets-import-row";
pub const OTLP_QUEUE: &str = "otlp.queue";
pub const OTLP_DNS: &str = "otlp.dns";
pub const OTLP_LOOKUPS: &str = "otlp.lookups";
pub const OTLP_HOST_BYTES: &str = "otlp.host-bytes";
pub const OTLP_ENDPOINT_BYTES: &str = "otlp.endpoint-bytes";
pub const LLSD_PARSED_BYTES: &str = "llsd.parsed-bytes";
pub const LLSD_BINARY_DEPTH: &str = "llsd.binary-depth";
pub const LLSD_XML_DEPTH: &str = "llsd.xml-depth";
pub const LLSD_XML_ATTRS: &str = "llsd.xml-attrs";
pub const LLSD_XML_NS_DECLS: &str = "llsd.xml-ns-decls";
pub const LLSD_NOTATION_DEPTH: &str = "llsd.notation-depth";
pub const DB_POOL: &str = "db.pool";
pub const DB_TIMEZONE: &str = "db.timezone";
pub const TEXTURE_BYTES: &str = "texture.bytes";
pub const TEXTURE_FACES: &str = "texture.faces";
pub const TEXTURE_BITFIELD: &str = "texture.bitfield";
pub const MAPTILE_TEXTURE_SAMPLES: &str = "maptile.texture-samples";
pub const MAPTILE_PRIM_COUNT: &str = "maptile.prim-count";
pub const MAPTILE_TEXTURE_CHANNEL: &str = "maptile.texture-channel";
pub const MAPTILE_EDGE_BOUND: &str = "maptile.edge-bound";
pub const EXTRA_BYTES: &str = "extra.bytes";
pub const REDACT_SECRETS: &str = "log.redact-secrets";
pub const LOG_RECORD_BYTES: &str = "log.record-bytes";
pub const CONSOLE_SESSIONS: &str = "console.sessions";
pub const TERRAIN_EDGE: &str = "terrain.edge";
pub const TERRAIN_BLOB: &str = "terrain.blob";
pub const TERRAIN_IMAGE_BYTES: &str = "terrain.image-bytes";
pub const TERRAIN_IMAGE_EDGE: &str = "terrain.image-edge";
pub const TERRAIN_TERRAGEN_EDGE: &str = "terrain.terragen-edge";
pub const PHYSICS_CONTACTS: &str = "physics.contacts";
pub const PHYSICS_COMPLEXITY_REFUSALS: &str = "physics.complexity-refusals";
pub const PHYSICS_MESH_POINTS: &str = "physics.mesh-points";
pub const PHYSICS_PRIM_POINTS: &str = "physics.prim-points";
pub const PHYSICS_METRICS_REGIONS: &str = "physics.metrics-regions";
pub const PHYSICS_PROBE_TOKEN_BYTES: &str = "physics.probe-token-bytes";
pub const PHYSICS_PRIM_CELLS: &str = "physics.prim-cells";
pub const PHYSICS_OBSERVATION_WALL: &str = "physics.observation-wall";
pub const REGION_ENVIRONMENT_ALTITUDES: &str = "region.environment-altitudes";
pub const REGION_ENVIRONMENT_BYTES: &str = "region.environment-bytes";
/// The keyframes in one of the five track lists, counted as they are pushed.
pub const REGION_ENVIRONMENT_TRACK_ENTRIES: &str = "region.environment-track-entries";
pub const REGION_ENVIRONMENT_FRAMES: &str = "region.environment-frames";
/// The entries in one of the two frame dictionaries, counted as they are stored.
pub const REGION_ENVIRONMENT_FRAME_ENTRIES: &str = "region.environment-frame-entries";
pub const ROOT_AGENTS: &str = "region.root-agents";
pub const ROOT_BYPASS: &str = "region.root-bypass";
/// Root presences one scene may hold before an NPC create is refused:
/// `[NPC] MaxNumberNPCsPerScene`, field initial 40 (`NPCModule.cs` 48). The
/// gate is `m_MaxNumberNPCperScene > 0` (162–166), so a configured 0 and a
/// negative value are both unlimited (Q627).
pub const NPC_CAP: &str = "region.npc-cap";
/// Visual-parameter and baked-texture bytes one NPC create or NPC appearance
/// change may carry in total (Q628). The pin's module reads no cap off the
/// `AvatarAppearance` it copies (`NPCModule.cs` 137–139, 204–212); Ferroan
/// bounds the bytes before it keeps them, at the same 1 MiB the avatar service
/// puts on stored appearance rows (`avatar.row-bytes`).
pub const NPC_APPEARANCE_BYTES: &str = "region.npc-appearance-bytes";
/// Bytes one NPC name or group title may carry at the create door (Q628). The
/// pin's module reads no cap. 255 is the class the pin itself writes these
/// strings in: `SendAgentDataUpdate` carries first, last and group title
/// through `Util.StringToBytes256`, which truncates at 255
/// (`LLClientView.cs` 3174–3178, `Util.cs` 2880–2883). The avatar block's
/// NameValue is a two-byte length field (`LLClientView.cs` 7560–7561), so
/// text with no bound would eventually wrap the block it lands in.
pub const NPC_NAME_BYTES: &str = "region.npc-name-bytes";
/// Bytes one outfit name may carry at the bot create door (Q631). The pin reads
/// no cap: `BotManager.cs` 491-504 folds and hashes the name into the outfit
/// key (326) and the writes P5.47c ports keep it as a map key. 255 is the class
/// the pin writes the strings beside it in (`Util.StringToBytes256` truncates
/// there, `Util.cs` 2880-2883). Charged before the name is folded, hashed or
/// kept, under the route `bot.create`.
pub const BOT_OUTFIT_NAME_BYTES: &str = "region.bot-outfit-name-bytes";
/// Outfit entries one owner may hold in the region's bot session (Q515). The
/// name bound above bounds each entry's text and not their number, and the pin
/// reads no count cap at all: `BotManager.cs` 1611-1622 inserts under the owner's
/// entry for the folded key with no test on how many it holds, so a script that
/// varies the name grows both maps and a copy of the owner's look with every
/// entry. 1024 is the class `region.bot-nav-points` keeps and is far past any
/// avatar's wardrobe. An owner already holding the key is replacing an entry and
/// is never refused. Charged before the write, under the route `bot.create` by
/// the store and `bot.save-appearance` by the two `os*SaveAppearance` doors.
pub const BOT_OUTFIT_ENTRIES: &str = "region.bot-outfit-entries";
/// Bytes one stored outfit entry's copied look may carry at the two
/// `os*SaveAppearance` doors (Q515). Every entry owns a copy of the owner's
/// look — `BotManager.cs` 1610 copies the whole `AvatarAppearance` per entry
/// and 1611-1622 keeps every copy — and the entry bound above counts entries
/// and not their bytes, while the pin reads no cap on any of it. 1 MiB is the
/// measurement and the value the NPC create door's `region.npc-appearance-bytes`
/// keeps, the same the avatar service puts on stored appearance rows
/// (`avatar.row-bytes`). Charged on the copied look's visual-parameter and
/// baked-texture bytes before the write, under the route `bot.save-appearance`.
pub const BOT_OUTFIT_APPEARANCE_BYTES: &str = "region.bot-outfit-appearance-bytes";
/// Active persistent bots one parcel may hold (Q632). `[BotPersistence]
/// MaxPerParcel`, default 10 (`BotPersistenceManager.cs` 137). The pin reads no
/// unlimited gate: `CheckCapacityLimits` 629-638 compares `count >= cap` over
/// the parcel's active rows, so a configured 0 and a negative value both refuse
/// every bot, unlike the NPC cap's `> 0` test. `region.bot-persistent-per-owner`
/// and `region.bot-persistent-per-region` are the other two of the three; the
/// capacity test reports whichever it reaches first, in the pin's order.
pub const BOT_PERSISTENT_PER_PARCEL: &str = "region.bot-persistent-per-parcel";
/// Active persistent bots one owner may hold in one region (Q632).
/// `[BotPersistence] MaxPerOwner`, default 15 (`BotPersistenceManager.cs` 138),
/// counted over the owner's active rows in this region (616-626). Same
/// `>=` test and no unlimited gate as `region.bot-persistent-per-parcel`.
pub const BOT_PERSISTENT_PER_OWNER: &str = "region.bot-persistent-per-owner";
/// Active persistent bots one region may hold (Q632). `[BotPersistence]
/// MaxPerRegion`, default 50 (`BotPersistenceManager.cs` 139), counted over the
/// region's active rows (606-613). The pin tests it first, so a store at both
/// this cap and the owner's answers `REGION_CAP`; the same `>=` test and no
/// unlimited gate as the other two.
pub const BOT_PERSISTENT_PER_REGION: &str = "region.bot-persistent-per-region";
/// Active persistent-bots rows one region read may carry (Q633). The pin reads
/// every active row of the region with no `LIMIT` (`BotPersistenceManager.cs`
/// 922-931 for the load, 806 for the orphan sweep, 1296-1301 for the list), and
/// the only thing keeping that read bounded is the write-side invariant: a row
/// is inserted only while the region's active count is below `MaxPerRegion`
/// (606-613, `region.bot-persistent-per-region`). A store file holding more
/// active rows than the cap — a cap lowered between restarts, or one seeded from
/// elsewhere — breaks that invariant, and the three reads
/// (`load_persistent_bots`, `RunCleanup`'s orphan sweep, `ListActiveBots`) would
/// each size a `Vec`, a per-row loop and the respawn queue from the unbounded
/// count. Each read is therefore bounded at the configured `MaxPerRegion` (one
/// row past it is fetched to tell "at the cap" from "over it"), reporting this
/// id and keeping the cap's worth when the file holds more. A legitimate region
/// — active rows at or below the cap — is never truncated and never reports, so
/// the bound changes nothing the pin's own write path allows; it only bounds the
/// read of a file that already violates the invariant the write maintains.
/// Charged under the route of the read that hit it (`bot.load-persistent`,
/// `bot.cleanup`, `bot.admin`).
pub const BOT_PERSISTENT_ACTIVE_ROWS: &str = "region.bot-persistent-active-rows";
/// Bytes one stored bot appearance may carry (Q632). The pin reads no cap:
/// `SetPersistent` packs the presence's appearance and writes the result
/// (`BotPersistenceManager.cs` 294-310, 353-354) whatever its size. 1 MiB is
/// the class `region.npc-appearance-bytes` puts on an NPC create, and the bound
/// is charged before any byte is bound into the insert, under the route
/// `bot.set-persistent`.
pub const BOT_APPEARANCE_BYTES: &str = "region.bot-appearance-bytes";
/// Bytes each of a stored bot's two names may carry (Q632). The pin reads no
/// cap: `SetPersistent` writes `sp.Firstname ?? "Bot"` and
/// `sp.Lastname ?? "Resident"` (`BotPersistenceManager.cs` 344-345) whatever
/// their length. 255 is the class the pin writes these strings in, and the same
/// number `region.npc-name-bytes` and `region.bot-outfit-name-bytes` use.
/// Charged before either name is bound into the insert, under the route
/// `bot.set-persistent`. Q633 charges the same bound again on the two reads
/// that fetch the columns back — `load_persistent_bots` and `ListActiveBots`
/// (`RunCleanup`'s orphan sweep reads no name) — each SELECT fetching the cell
/// through `substr(CAST(cell AS BLOB), 1, 256)` so an over-length name in a file
/// seeded elsewhere never reaches a Rust `String`.
pub const BOT_NAME_BYTES: &str = "region.bot-name-bytes";
/// Bytes one other stored cell of `persistent_bots` may carry on a read (Q633).
/// The pin reads no cap on any of them: the six uuid cells are `UUID.Parse` of
/// `reader.GetString` (`BotPersistenceManager.cs` 940-945 for the load,
/// 1310-1311 and 1316 for the list), the three timestamps are `DateTime.Parse`
/// (965-968), and `tags`/`custom_data` are `GetString` behind an `IsDBNull` test
/// (953-954) — and the table declares none of them a length SQLite enforces
/// (188-215). 64 KiB is far past the widest cell the pin's own writers produce
/// (36 characters for a `UUID.ToString()`, the round-trip timestamp's 28, NULL
/// for `custom_data` on every insert at 357, and a JSON array of tag strings for
/// `tags` at 313-316) and is the same number `extra.bytes` puts on a stored
/// per-object payload. Each of the three reads fetches every such cell through
/// `substr(CAST(cell AS BLOB), 1, 65537)`, so a wide cell in a file seeded
/// elsewhere is never materialised, and charges it per cell under the route of
/// the read that fetched it (`bot.load-persistent`, `bot.cleanup`,
/// `bot.admin`). A refused uuid or timestamp cell refuses its row, a refused
/// `tags`/`custom_data` cell degrades to the pin's own NULL, and a refused
/// `expires_at` refuses its row rather than reading as no expiry.
pub const BOT_PERSISTENT_CELL_BYTES: &str = "region.bot-persistent-cell-bytes";
/// Waypoints one `SetBotNavigationPoints` call may carry (Q634). The pin reads
/// no cap: `BotManager.cs` 628 keeps the list as given and the nav poll walks
/// it (749–837). The parallel travel-mode list (629, read per index at
/// 706–708) rides the same script input and is charged against the same bound;
/// Ferroan refuses either list past the cap before any of it is kept. 1024 is
/// far past any patrolled route and bounds the teleport chain's recursion
/// (713–720) at the same number. Charged under the route `bot.navigation`.
pub const BOT_NAV_POINTS: &str = "region.bot-nav-points";
pub const REGION_PENDING_UPLOADS: &str = "region.pending-uploads";
pub const REGION_AGENT_UPLOADS: &str = "region.agent-uploads";
pub const REGION_CAP_BODY_BYTES: &str = "region.cap-body-bytes";
pub const REGION_AGENT_CAPS: &str = "region.agent-caps";
pub const OBJECT_MEDIA_LLSD: &str = "region.object-media-llsd";
pub const OBJECT_MEDIA_UPDATE_BYTES: &str = "region.object-media-update-bytes";
pub const OBJECT_MEDIA_WHITELIST_BYTES: &str = "region.object-media-whitelist-bytes";
pub const OBJECT_MEDIA_URL_BYTES: &str = "region.object-media-url-bytes";
pub const OBJECT_MEDIA_UPDATE_FACES: &str = "region.object-media-update-faces";
pub const OBJECT_MEDIA_WHITELIST_ENTRIES: &str = "region.object-media-whitelist-entries";
pub const EXPERIENCE_LLSD: &str = "region.experience-llsd";
/// The agent entries `ExperienceModule.m_ExperiencePermissions` (25) holds,
/// filled at connect by `OnNewClient` (113-116) and read by the permission
/// cache's consumers (Q644). The pin caps nothing and never removes an agent
/// entry; Ferroan keeps the soonest-connected agent out when a new one arrives
/// past the cap, and the evicted agent's next read answers as an agent the
/// cache never saw — the empty lists and `None` the pin answers for one.
pub const EXPERIENCE_PERMISSION_CACHE: &str = "region.experience-permission-cache";
/// The rows one agent entry of `ExperienceModule.m_ExperiencePermissions` (25)
/// holds. The pin's per-agent dictionary caps nothing: an `OnNewClient` fill
/// (113-116) stores every pair the service reply carries and
/// `SetExperiencePermissions` (367-387) adds one row per successful service
/// write. Ferroan keeps 4096 rows per entry — a fill past the bound keeps the
/// reply's first rows and a write past it stores nothing, the service write's
/// answer untouched — each reporting the drop on the route of the write that
/// hit it (Q644). `experience.list-rows` bounds the in-process service's
/// store reads and covers neither the remote connector's replies nor these
/// writes.
pub const EXPERIENCE_PERMISSION_ROWS: &str = "region.experience-permission-rows";
pub const REGION_CHILD_DESTINATIONS: &str = "region.child-destinations";
pub const REGION_CHILD_NOTICES: &str = "region.child-notices";
pub const REGION_CHILD_ADMISSIONS: &str = "region.child-admissions";
/// Transport attempts one serve-end Presence logout may make
/// (`region.presence-logout`, Q269). Only a transport failure retries; a
/// refused reply is the service's verdict and is returned without one. The
/// report counts the attempts the exhausted logout spent.
pub const REGION_PRESENCE_LOGOUT: &str = "region.presence-logout";
pub const PROBE_SERVICE_ATTEMPT: &str = "probe.service-attempt";
pub const REGION_PARCELS: &str = "region.parcels";
pub const REGION_SPAWN_POINTS: &str = "region.spawn-points";
pub const GROUPS_MEMBERSHIP_ROWS: &str = "groups.membership-rows";
pub const GROUPS_COLUMN_BYTES: &str = "groups.column-bytes";
pub const GROUPS_REQUEST_BYTES: &str = "groups.request-bytes";
pub const GROUPS_QUERY_BYTES: &str = "groups.query-bytes";
pub const GROUPS_REPLY_ROWS: &str = "groups.reply-rows";
pub const GROUPS_STORE_ROWS: &str = "groups.store-rows";
pub const GROUPS_STORE_ROW_BYTES: &str = "groups.store-row-bytes";
pub const GROUPS_MAX_BANS: &str = "groups.max-bans";
pub const GROUPS_BAN_ENTRIES: &str = "groups.ban-entries";
pub const GROUPS_NOTICE_REPLY_BYTES: &str = "groups.notice-reply-bytes";
pub const GROUPS_GATHER_PENDING: &str = "groups.gather-pending";
pub const REGION_PARCEL_ACCESS: &str = "region.parcel-access";
/// Access and ban rows one parcel may hold when a `ParcelAccessListUpdate`
/// appends to the live list (Q651). The pin places no cap on this path:
/// `LandObject.UpdateAccessList` (`LandObject.cs` 1155-1165) appends every
/// entry of the packet to a copy of `LandData.ParcelAccessList`, and the
/// module's gates (683-730) read the `0x1B` mask, the estate's `TaxFree`, the
/// powers the flags ask for and `CanEditParcelProperties` and nothing else.
/// The only bounds the path is subject to are the wire's — the entry count is
/// one byte, so one update carries at most 255 entries, and the 4096-byte
/// `UDPPacketBuffer` the pin receives straight into without comparing `nbytes`
/// against it (`OpenSimUDPBase.cs` 298-311) caps a non-compressible update near
/// 167 — and neither bounds what a parcel
/// accumulates across updates, because a resend of a transaction id inside its
/// 30 s window appends again with no dedup (1126-1152). Ferroan bounds **one
/// parcel's** stored list at the 65,536 the region load (`region.parcel-access`)
/// and the archive load (`oar.parcel-access`) also use: the three share the
/// value and not the reach, those two counting a region's rows on load and one
/// load's parcel files while this counts a single parcel, so the aggregate
/// across parcels grown by updates is bounded by none of them. It counts live
/// rows — an update the cap refuses first drops, on the work copy, the rows
/// `LandObject.ExpireAccessList` (2126-2129) would have taken — and it records
/// no transaction id, so the next packet of a refused transaction is a first
/// packet and clears again.
pub const REGION_PARCEL_ACCESS_UPDATE: &str = "region.parcel-access-update";
pub const REGION_PARCEL_BYTES: &str = "region.parcel-bytes";
/// Entries the `ParcelInfoRequest` reply cache holds (Q701b). One entry is
/// one parcel id's snapshot of the land, its parsed x/y and the region access
/// the miss captured; the pin's cache is unbounded, so the bound is Ferroan's.
pub const REGION_PARCEL_INFO_CACHE: &str = "region.parcel-info-cache";
/// The text bytes the `ParcelInfoRequest` reply cache's entries retain
/// (Q701b). One entry's charge is its snapshot's Name and Description UTF-8
/// lengths; the pin's entries hold a reference to the live `LandData` and
/// never duplicate the text, so the bound is Ferroan's.
pub const REGION_PARCEL_INFO_TEXT_BYTES: &str = "region.parcel-info-text-bytes";
pub const REGION_OBJECTS: &str = "region.objects";
pub const REGION_TAKE_JOBS: &str = "region.take-jobs";
/// Buy jobs the frame's queue holds (`region.buy-jobs`, Q711). One job is one
/// admitted `ObjectBuy` block whose sale type sends the item to the inventory
/// or asset services (a Copy or a Contents buy); an Original buy never queues.
pub const REGION_BUY_JOBS: &str = "region.buy-jobs";
/// Notecard assets the frame's queue holds (`region.notecard-assets`, Q537).
/// One job is one admitted `osMakeNotecard` whose asset is on its way to the
/// asset service's `Store`. The pin stores synchronously inside the deferred
/// call and cannot queue; Ferroan's frame thread does no I/O (D6), so the
/// hand-off is bounded and a job past the bound is refused and reported while
/// the inventory item still lands — the pin's own store failure leaves the
/// item pointing at an asset the service never took, and this leaves it the
/// same way.
pub const REGION_NOTECARD_ASSETS: &str = "region.notecard-assets";
pub const REGION_CROSS_JOBS: &str = "region.cross-jobs";
pub const REGION_CROSS_POST_BYTES: &str = "region.cross-post-bytes";
pub const REGION_INVENTORY_REZ_JOBS: &str = "region.inventory-rez-jobs";
/// Script-rez jobs the frame's queue holds (`region.script-rez-jobs`, Q450d).
/// One job is one `llRezObject` or `llRezAtRoot` call that passed every check
/// reading no asset and is waiting for the region's worker to read the object
/// asset the frame thread cannot fetch (D39).
pub const REGION_SCRIPT_REZ_JOBS: &str = "region.script-rez-jobs";
/// Bytes one script rez's inventory item name may carry
/// (`region.script-rez-item-bytes`, Q450d): the engine's own ceiling on one
/// LSL string, `ferroan_scripting::MAX_STRING_LEN`.
pub const REGION_SCRIPT_REZ_ITEM_BYTES: &str = "region.script-rez-item-bytes";
pub const REGION_GIVE_JOBS: &str = "region.give-jobs";
/// Folders one folder-give job creates (`region.give-folders`, Q626): the
/// copies `Scene.GiveInventoryFolder` stores, one per folder of the sender's
/// subtree. Past the ceiling the job stops and posts nothing; the copies
/// stored before it stay with the recipient, as the pin's own unbounded
/// recursion cannot reach.
pub const REGION_GIVE_FOLDERS: &str = "region.give-folders";
/// Items one folder-give job gives (`region.give-items`, Q626): every item of
/// the sender's subtree the bucket's id set names, each through the item give.
/// The same stop as the folder ceiling's.
pub const REGION_GIVE_ITEMS: &str = "region.give-items";
/// Folder collections one folder-give job's bulk walk reads
/// (`region.give-walk-folders`, Q626): the `GetFolderContent` reads
/// `SendBulkUpdateInventoryFolderRecursive` makes over the copies it walks.
/// Past the ceiling the walk refuses and the job posts nothing.
pub const REGION_GIVE_WALK_FOLDERS: &str = "region.give-walk-folders";
/// Item rows one folder-give job's bulk walk collects
/// (`region.give-walk-items`, Q626): the rows the walk's packets accumulate
/// before the frame delivers them. The same stop as the walk-folder ceiling's.
pub const REGION_GIVE_WALK_ITEMS: &str = "region.give-walk-items";
/// Remote-load starts the frame's queue holds (`region.remote-load-jobs`,
/// Q452). One job is one admitted `llRemoteLoadScriptPin` start whose copied
/// item has landed; the pin rez's on the calling run itself
/// (`Scene.Inventory.cs` 2753–2856), and the frame does no I/O (D39), so the
/// asset fetch rides the region's remote-load worker and this bounds the
/// starts it holds. A full queue refuses the post: the copy stays and the
/// script hears the refusal the way the pin's `catch` hears an exception.
pub const REGION_REMOTE_LOAD_JOBS: &str = "region.remote-load-jobs";
pub const REGION_UNREADABLE_PRIMS: &str = "region.unreadable-prims";
pub const REGION_BACKUP_FRAMES: &str = "region.backup-frames";
pub const REGION_LINKSET_PRIMS: &str = "region.linkset-prims";
/// Most bytes a `prims.linksetdata` cell can carry and still load into a
/// store (Q667).
pub const REGION_LINKSET_COLUMN_BYTES: &str = "region.linkset-column-bytes";
/// The parsed notecards one region's notecard cache holds (Q375). The pin's
/// `PhloxNotecardCache` has no bound; a card over the bound is answered from
/// its fetch and not cached.
pub const REGION_NOTECARD_CACHE_ENTRIES: &str = "region.notecard-cache-entries";
/// The bytes one region's notecard cache holds: the stored cards' text plus
/// 32 bytes per line (Q375). The pin's cache has no bound; a card over the
/// bound is answered from its fetch and not cached.
pub const REGION_NOTECARD_CACHE_BYTES: &str = "region.notecard-cache-bytes";
/// The notecard fetch jobs one region's queue holds and the region's notecard
/// worker has not taken yet (Q375). The pin queues every miss on the process-wide
/// thread pool with no bound; a full queue answers the read the fetch-failure
/// shape — the query key, the fetch's pause and the miss shout — and reports here.
pub const REGION_NOTECARD_FETCH_JOBS: &str = "region.notecard-fetch-jobs";
/// Maximum root and child prims retained for one linkset (D42).
pub const MAX_LINKSET_PRIMS: u64 = 10_000;
pub const OBJECT_COALESCED_PRIMS: &str = "object.coalesced-prims";
pub const OBJECT_UPDATE_FIELD: &str = "object.update-field";
pub const OBJECT_XML_BYTES: &str = "object.xml-bytes";
pub const OBJECT_TASK_ITEMS: &str = "object.task-items";
pub const OBJECT_MATERIAL_NOTATION_BYTES: &str = "object.material-notation-bytes";
pub const OBJECT_CREATE_UPDATE_TEXT: &str = "object.create-update-text";
/// The bulk-update packet's text fields, cut the way
/// `object.create-update-text` cuts them (Q683).
pub const OBJECT_BULK_UPDATE_TEXT: &str = "object.bulk-update-text";
/// One `InventoryDescendents` item block's text fields (`object.descendents-text`,
/// Q711): `Util.StringToBytes256` cuts the Name and Description the same way
/// the create-update reply's are cut, and the cut reports here.
pub const OBJECT_DESCENDENTS_TEXT: &str = "object.descendents-text";
pub const REGION_SCENE_INBOUND: &str = "region.scene-inbound";
pub const REGION_INBOUND_RETRY: &str = "region.inbound-retry";
pub const REGION_ENTITY_UPDATES: &str = "region.entity-updates";
pub const REGION_AVATAR_PACKETS: &str = "region.avatar-packets";
/// Text fields of the `RegionInfo` packet, cut to the one-byte length the
/// template gives them.
pub const REGION_INFO_TEXT: &str = "region.info-text";
/// Region-info writes queued for the write worker and not taken yet
/// (`region.info-writes`, Q616). Every path that writes the stored
/// `RegionSettings` queues here: the `DispatchRegionInfo` cap, the (260)
/// `setregioninfo` method and the two (260) estate-terrain methods (Q621),
/// one job per (260) packet whatever its parameter-block count. The pin's cap
/// path writes synchronously on the HTTP thread and its (260) path runs on the
/// client's 5000-job packet queue, so the bound is Ferroan's own.
pub const REGION_INFO_WRITES: &str = "region.info-writes";
/// Converted blocks one (260) terrain packet may put on the write queue
/// (`region.terrain-blocks`, Q621). The pin's `foreach` over a packet's
/// parameter blocks (`LLClientView.cs` 11059, 11077) fires one event per
/// block and each handler saves and fans out (`EstateManagementModule.cs`
/// 681-683, 710-712), with no bound on the count beyond the wire. Ferroan
/// keeps the packet's prefix and cuts the rest, reporting here.
pub const REGION_TERRAIN_BLOCKS: &str = "region.terrain-blocks";
/// Converted ids one (260) `estatechangecovenantid` packet may put on the
/// write queue (`region.covenant-blocks`, Q724). The pin's `foreach` over the
/// packet's parameter blocks (`LLClientView.cs` 11140-11144) fires one event
/// per block and each handler stores the row (`EstateManagementModule.cs`
/// 793-795), with no bound on the count beyond the wire. Ferroan keeps the
/// packet's prefix and cuts the rest, reporting here (D257).
pub const REGION_COVENANT_BLOCKS: &str = "region.covenant-blocks";
/// Entries one damage batch may hold (`region.damage-batch`, Q572). The pin's
/// `ApplyDamage` takes a `List<DamageEntry>` with no cap; the only batches it
/// builds are the physics frame's, one entry per contact, which
/// `JoltScene._contactBufMax` caps.
pub const REGION_DAMAGE_BATCH: &str = "region.damage-batch";
/// Appearance save jobs the frame has made due and the region's save worker
/// has not taken yet (`region.appearance-saves`).
pub const REGION_APPEARANCE_SAVES: &str = "region.appearance-saves";
/// Terrain save jobs the frame's tick has handed off and the region's store
/// worker has not taken yet (`region.terrain-saves`, Q382). One job is one
/// tainted heightmap on its way to the region's `terrain` row. The pin's tick
/// stores synchronously on the frame thread and cannot queue; Ferroan's store
/// runs on its own task (D6), so the hand-off is bounded and a job past the
/// bound is refused and reported while the map keeps its save flag.
pub const REGION_TERRAIN_SAVES: &str = "region.terrain-saves";
/// Terrain patch `LayerData` packets a viewer's terrain check has produced
/// and the viewer's circuit has not taken yet (`region.terrain-patches`,
/// Q624). The pin writes each tainted patch straight out
/// (`SendToClients`' legacy branch, `TerrainModule.cs` 1152-1161); Ferroan
/// queues them per viewer and the circuit moves them onto its land bucket
/// only while that bucket's ACK gate has room, so a viewer that stops
/// acknowledging leaves them here. A push past the
/// bound refuses the newest patch and reports this limit, as
/// `region.avatar-packets` does for the avatar queue.
pub const REGION_TERRAIN_PATCHES: &str = "region.terrain-patches";
/// The configured `[Startup] UpdateTerrainEveryNFrames` the frame's terrain
/// tick divides by (`region.terrain-frames`, Q382). Zero would divide by zero
/// and a value past the bound would space the tick past reason; Ferroan
/// refuses both at open and reports this limit, as the backup interval does
/// (`region.backup-frames`).
pub const REGION_TERRAIN_FRAMES: &str = "region.terrain-frames";
pub const REGION_AGENT_ANIMATIONS: &str = "region.agent-animations";
/// Animation overrides one presence keeps (`region.animation-overrides`, Q476).
/// The pin's `MovementAnimationOverrides` dictionary is uncapped; a script may
/// set an override per call, so Ferroan refuses a set past the count.
pub const REGION_ANIMATION_OVERRIDES: &str = "region.animation-overrides";
pub const REGION_NAME_LOOKUPS: &str = "region.name-lookups";
pub const REGION_NAME_CIRCUIT_LOOKUPS: &str = "region.name-circuit-lookups";
pub const REGION_NAME_CACHE: &str = "region.name-cache";
pub const REGION_NAME_REPLIES: &str = "region.name-replies";
/// Finished world-map reply batches one circuit may hold.
pub const REGION_MAP_BLOCK_REPLIES: &str = "region.map-block-replies";
pub const PRESENCE_AGENT_IDS: &str = "presence.agent-ids";
pub const PRESENCE_CACHE: &str = "presence.cache-entries";
pub const PRESENCE_NULL_SESSIONS: &str = "presence.null-sessions";
pub const PRESENCE_FIELDS: &str = "presence.fields";
pub const PRESENCE_ROW_BYTES: &str = "presence.row-bytes";
pub const PRESENCE_RESULTS: &str = "presence.results";
pub const GRIDUSER_CACHE_ENTRIES: &str = "griduser.cache-entries";

/// Bytes in the `NAME` field of a grid name lookup, measured before the
/// `RegionURI` parse and before the `LIKE` pattern is built from it. C# reads
/// any length the request body carries.
pub const GRID_NAME_BYTES: &str = "grid.name-bytes";

/// The `MAX` field of `get_regions_by_name`. C# reads any `Int32`; Ferroan
/// refuses past the rows one regions lookup can return, because a larger value
/// cannot answer more rows than `regions.results` allows.
pub const GRID_SEARCH_MAX: &str = "grid.search-max";

/// The area of the snapped `get_region_range` box, in 256 m region cells. C#
/// reads any four `Int32` world coordinates; Ferroan refuses a box spanning
/// more than 1,048,576 cells (1024 x 1024, a 256 km x 256 km area), because
/// the store answers at most `regions.results` rows from any box and no map or
/// grid client asks for a world-sized one.
pub const GRID_RANGE_AREA: &str = "grid.range-area";

/// Rows the client reads from a grid name search reply. C#'s handler builds a
/// block for every row the grid service answers, and the cap the handler asks
/// for (20) is not a filter; Ferroan bounds the rows it reads at 256, above the
/// recorded 25-row over-cap case, so a grid service that answers more than the
/// cap does not make the region do unbounded work per viewer search.
pub const GRID_NAME_SEARCH_ROWS: &str = "grid.name-search-rows";

/// Rows one `Friends` read may return. C#'s plugins return every row the query
/// finds; Ferroan refuses past this, because the reply copies every row.
pub const FRIENDS_ROWS: &str = "friends.rows";

/// Total column text one `Friends` read may keep.
pub const FRIENDS_ROW_BYTES: &str = "friends.row-bytes";

/// Rows one `MuteList` read may return, which is also the number of entries one
/// mute-list reply may carry.
pub const MUTELIST_ROWS: &str = "mutelist.rows";

/// Total column text one `MuteList` read may keep, and so the bytes one mute
/// list reply may carry before it is base64-encoded.
pub const MUTELIST_ROW_BYTES: &str = "mutelist.row-bytes";

pub const CHILD_POSITION_ENDPOINTS: &str = "region.child-position-endpoints";
pub const NEIGHBOUR_DNS: &str = "region.neighbour-dns";
pub const LIVE_PORT_BASE: &str = "live.port-base";
pub const CAPTURE_WRITER_QUEUE: &str = "capture.writer-queue";
pub const CAPTURE_FILE_BYTES: &str = "capture.file-bytes";
pub const LIVE_LOG_BYTES: &str = "live.log-bytes";
pub const LIVE_MEMORY_STATUS_BYTES: &str = "live.memory-status-bytes";
pub const LIVE_MEMORY_POINTS: &str = "live.memory-points";
pub const GATE_MANIFEST: &str = "gate.manifest";
pub const GATE_EVIDENCE: &str = "gate.evidence";
pub const GATE_FIXTURE: &str = "gate.fixture";
pub const BOT_OBSERVER_HISTORY: &str = "bot.observer-history";
pub const BOT_FERROBOT_CHAT: &str = "bot.ferrobot-chat";
pub const BOT_HOP_STILL: &str = "bot.hop-still";
pub const SLUA_ARCHIVE_BYTES: &str = "slua.archive-bytes";
pub const SLUA_EXPANDED_BYTES: &str = "slua.expanded-bytes";
pub const SLUA_ARCHIVE_ENTRIES: &str = "slua.archive-entries";
pub const SLUA_GLOBAL_HEADER_BYTES: &str = "slua.global-header-bytes";
pub const SLUA_OUTPUT_BYTES: &str = "slua.output-bytes";
pub const SLUA_LIST_ENTRIES: &str = "slua.list-entries";
pub const SLUA_SOURCE_FILE_BYTES: &str = "slua.source-file-bytes";
pub const SLUA_TREE_ENTRIES: &str = "slua.tree-entries";
pub const SLUA_TREE_BYTES: &str = "slua.tree-bytes";
pub const BOT_LOGIN_BODY: &str = "bot.login-body";
pub const BOT_LOGIN_REDIRECTS: &str = "bot.login-redirects";
pub const BOT_SEED_BODY: &str = "bot.seed-body";
pub const BOT_EVENT_BODY: &str = "bot.event-body";
pub const BOT_PENDING_ACKS: &str = "bot.pending-acks";
pub const BOT_DROPPED_NOTICES: &str = "bot.dropped-notices";
pub const PHYSICS_STEPS_PER_FRAME: &str = "physics.steps-per-frame";
pub const PHYSICS_VEHICLE_HALCYON_STEPS: &str = "physics.vehicle-halcyon-steps";
pub const PHYSICS_VEHICLE_SOLVER_PANELS: &str = "physics.vehicle-solver-panels";
pub const PHYSICS_SCENE_BODIES: &str = "physics.scene-bodies";
pub const PHYSICS_SCENE_CHARACTERS: &str = "physics.scene-characters";
pub const PHYSICS_SCENE_HEIGHTS: &str = "physics.scene-heights";
pub const PHYSICS_REQUEST_QUEUE: &str = "physics.request-queue";
pub const PHYSICS_CAMERA_RAY_BACKLOG: &str = "physics.camera-ray-backlog";
pub const PHYSICS_MAX_BODIES: &str = "physics.max-bodies";
/// Entries one material-setter batch may carry: the scene's box slots.
pub const PHYSICS_MATERIAL_BATCH: &str = "physics.material-batch";
pub const PARCEL_REPLY: &str = "parcel.reply";
/// Bytes one text string of a `ParcelPropertiesUpdate` cap body may carry
/// before the update is refused (Q660).
pub const PARCEL_CAP_TEXT: &str = "parcel.cap-text";
pub const PARCEL_TEXT: &str = "parcel.text";
/// Bytes one `Variable` string of an inbound `ParcelPropertiesUpdate` may
/// carry before the update is refused (Q647).
pub const PARCEL_UPDATE_TEXT: &str = "parcel.update-text";
/// Bytes one text field of the `ParcelInfoReply` may carry before the cut
/// reports it (Q701b): 63 for the name, 255 for the description and 255 for
/// the sim name. The pin's own two-argument `StringToBytes` cut reports the
/// first two; the sim name's bound is Ferroan's cut where the pin writes the
/// whole text under a truncating length byte (TB354).
pub const PARCEL_INFO_TEXT: &str = "parcel.info-text";
/// Bytes one text string of an outbound `ParcelMediaUpdate` may carry before
/// the cut reports it (Q661): 255 for the `MediaURL`, `MediaType` and
/// `MediaDesc`, the three fields `LLClientView.SendParcelMediaUpdate`
/// (13081-13097) fills through `Util.StringToBytes256`. The pin truncates at
/// the same 255 and reports nothing; Ferroan cuts at the same 255 and reports
/// it here, as `estate.floater-text` and `region.info-text` do.
pub const PARCEL_MEDIA_TEXT: &str = "parcel.media-text";
/// The rule the divide's metre walk runs under (Q649): the packet's four
/// bounds inside the region, so the walk visits at most the region's square
/// metres. The refusal reports the four bounds measured and the count that
/// broke the rule.
pub const PARCEL_DIVIDE_WALK: &str = "parcel.divide-walk";
pub const OAR_OWNER_LOOKUPS: &str = "oar.owner-lookups";
pub const OAR_PARCELS: &str = "oar.parcels";
pub const OAR_PARCEL_XML_BYTES: &str = "oar.parcel-xml-bytes";
pub const OAR_PARCEL_ACCESS: &str = "oar.parcel-access";
pub const OAR_PARCEL_BITMAP_BYTES: &str = "oar.parcel-bitmap-bytes";
pub const OAR_PARCEL_BITMAPS: &str = "oar.parcel-bitmaps";
pub const YENGINE_SOURCE_CHARS: &str = "yengine.source-chars";
pub const YENGINE_NAME_CHARS: &str = "yengine.name-chars";
pub const YENGINE_STRING_CHARS: &str = "yengine.string-chars";
pub const YENGINE_OBJECT_BYTES: &str = "yengine.object-bytes";
pub const YENGINE_HEADER_STRING: &str = "yengine.header-string";
pub const YENGINE_MIGRATE_BYTES: &str = "yengine.migrate-bytes";
pub const YENGINE_MIGRATE_ITEMS: &str = "yengine.migrate-items";
pub const YENGINE_MIGRATE_DEPTH: &str = "yengine.migrate-depth";
pub const YENGINE_MIGRATE_STRING: &str = "yengine.migrate-string";
pub const YENGINE_STATE_DOC_BYTES: &str = "yengine.state-doc-bytes";
pub const YENGINE_STATE_QUEUE: &str = "yengine.state-queue";
pub const YENGINE_STATE_DETECTS: &str = "yengine.state-detects";
pub const YENGINE_STATE_PARAMS: &str = "yengine.state-params";
pub const YENGINE_STATE_PLUGINS: &str = "yengine.state-plugins";
pub const YENGINE_STATE_VALUES: &str = "yengine.state-values";
pub const YENGINE_STATE_LIST_DEPTH: &str = "yengine.state-list-depth";
pub const YENGINE_VALUES_FILE_BYTES: &str = "yengine.values-file-bytes";
pub const REGEX_PATTERN_CHARS: &str = "regex.pattern-chars";
pub const REGEX_CLASS_DEPTH: &str = "regex.class-depth";
pub const FORMAT_CHARS: &str = "format.chars";
pub const FORMAT_PRECISION: &str = "format.precision";
pub const FORMAT_OUTPUT_CHARS: &str = "format.output-chars";
pub const REGEX_TREE_DEPTH: &str = "regex.tree-depth";
pub const REGEX_MATCH_TIMEOUT: &str = "regex.match-timeout";
pub const REGEX_SUBJECT_CHARS: &str = "regex.subject-chars";
pub const REGEX_REPLACEMENT_CHARS: &str = "regex.replacement-chars";
pub const REGEX_CAPTURE_CHARS: &str = "regex.capture-chars";
pub const REGEX_CAPTURE_RECORDS: &str = "regex.capture-records";
pub const REGEX_OUTPUT_CHARS: &str = "regex.output-chars";
/// One linkset pattern match's deadline (section 5 item 15, Q601). The pin's
/// `LinksetData.cs` 208, 257 and 280 build a `Regex` with no match timeout;
/// this is the bound Ferroan adds, under its own id rather than
/// [`REGEX_MATCH_TIMEOUT`], which D131's 250 ms gives to the `os` calls.
pub const LINKSET_PATTERN_MATCH_TIMEOUT: &str = "linkset.pattern-match-timeout";
/// The subject a linkset pattern match measures a key against (Q601). .NET caps
/// no subject and [`REGEX_SUBJECT_CHARS`] is the script engine's default, but a
/// key a stored column or a script can put in a linkset store is longer than
/// that, so the linkset bound carries a cap above the largest of the two and
/// this id reports a refusal neither path reaches. `add_or_update_key`
/// bounds no key length, so a key written past that cap is stored and then
/// refused here.
pub const LINKSET_SUBJECT_UNITS: &str = "linkset.subject-units";
pub const ESTATE_LIST_ROWS: &str = "estate.list-rows";
pub const ESTATE_TEXT_BYTES: &str = "estate.text-bytes";
/// Text fields of the estate floater's `estateupdateinfo` packet (260), cut
/// the way `region.info-text` cuts the `RegionInfo` packet's (Q715). The
/// (260) template gives every `ParamList` parameter a one-byte length
/// (`message_template.msg` 5761-5780), so the estate name and the abuse email
/// — the two parameters `LLClientView.SendDetailedEstateData` (6710, 6720)
/// fills from text — hold 254 bytes and the NUL. `Utils.StringToBytes`'
/// one-argument overload has no limit and would write a count the field cannot
/// hold, as TB298 records for `RegionInfo.SimName`; Ferroan cuts at the same
/// 255 and reports it here.
pub const ESTATE_FLOATER_TEXT: &str = "estate.floater-text";
pub const IM_MESSAGE_BYTES: &str = "im.message-bytes";
pub const IM_NAME_BYTES: &str = "im.name-bytes";
pub const IM_BUCKET_BYTES: &str = "im.bucket-bytes";
pub const IM_BUCKET_TEXT: &str = "im.bucket-text";
pub const IM_FIELD_BYTES: &str = "im.field-bytes";
pub const IM_GRID_ATTEMPTS: &str = "im.grid-attempts";
/// `fromAgentName` in an `ImprovedInstantMessage` the region writes to a
/// viewer (`im.viewer-name-bytes`).
pub const IM_VIEWER_NAME_BYTES: &str = "im.viewer-name-bytes";
/// `message` in an `ImprovedInstantMessage` the region writes to a viewer
/// (`im.viewer-message-bytes`).
pub const IM_VIEWER_MESSAGE_BYTES: &str = "im.viewer-message-bytes";

/// Floats one body-create descriptor carries that must be usable.
pub const PHYSICS_BODY_FINITE: &str = "physics.body-finite";
/// A prim physics input the pin's non-finite guard refuses: a value that is
/// not a finite number, or a size or half extent that is not strictly
/// positive, refused before it is stored or cooked.
pub const PHYSICS_PRIM_FINITE: &str = "physics.prim-finite";
/// Maximum retained hits in a scene ray response.
pub const PHYSICS_SCENE_RAY_HITS: &str = "physics.scene-ray-hits";
/// Maximum hits one sensor sweep cast or collide collector retains.
pub const PHYSICS_SENSOR_SWEEP_HITS: &str = "physics.sensor-sweep-hits";
/// Maximum sensor pairs one update's sweep mark set retains.
pub const PHYSICS_SENSOR_SWEEP_PAIRS: &str = "physics.sensor-sweep-pairs";
/// Unique bodies in one `jolt sensortest` overlap query window.
pub const PHYSICS_SENSOR_QUERY_HITS: &str = "physics.sensor-query-hits";
/// Avatars one `jolt avatarstatus` report may hold.
pub const PHYSICS_AVATAR_STATUS_AVATARS: &str = "physics.avatar-status-avatars";
/// Prims one `jolt vehiclestatus` report may hold.
pub const PHYSICS_VEHICLE_STATUS_PRIMS: &str = "physics.vehicle-status-prims";
pub const EMAIL_ADDRESS_CHARS: &str = "email.address-chars";
pub const EMAIL_MESSAGE_CHARS: &str = "email.message-chars";
pub const EMAIL_QUEUE: &str = "email.queue";
pub const EMAIL_THROTTLE_KEYS: &str = "email.throttle-keys";
pub const EMAIL_MAILBOXES: &str = "email.mailboxes";
pub const SCRIPT_HTTP_URL_BYTES: &str = "script-http.url-bytes";
pub const SCRIPT_HTTP_REQUEST_BYTES: &str = "script-http.request-bytes";
pub const SCRIPT_HTTP_HEADER_COUNT: &str = "script-http.header-count";
pub const SCRIPT_HTTP_VALUE_BYTES: &str = "script-http.value-bytes";
pub const SCRIPT_HTTP_PARAMETERS: &str = "script-http.parameters";
pub const SCRIPT_HTTP_PENDING: &str = "script-http.pending";
pub const SCRIPT_HTTP_THROTTLE_KEYS: &str = "script-http.throttle-keys";
pub const SCRIPT_HTTP_FILTER_ENTRIES: &str = "script-http.filter-entries";
pub const SCRIPT_HTTP_HOST_BYTES: &str = "script-http.host-bytes";
pub const LSL_HTTP_URLS: &str = "lsl-http.urls";
pub const LSL_HTTP_REQUESTS: &str = "lsl-http.requests";
pub const LSL_HTTP_HEADER_COUNT: &str = "lsl-http.header-count";
pub const LSL_HTTP_VALUE_BYTES: &str = "lsl-http.value-bytes";
pub const LSL_HTTP_BODY_BYTES: &str = "lsl-http.body-bytes";
pub const LSL_HTTP_HOST_BYTES: &str = "lsl-http.host-bytes";
pub const LSL_HTTP_URL_BYTES: &str = "lsl-http.url-bytes";
pub const LSL_HTTP_QUERY_BYTES: &str = "lsl-http.query-bytes";
pub const XMLRPC_BODY_BYTES: &str = "xmlrpc.body-bytes";
pub const XMLRPC_VALUE_BYTES: &str = "xmlrpc.value-bytes";
pub const XMLRPC_CHANNELS: &str = "xmlrpc.channels";
pub const XMLRPC_PENDING: &str = "xmlrpc.pending";
pub const XMLRPC_OUTBOUND: &str = "xmlrpc.outbound";
pub const SCRIPT_CHUNK_BYTES: &str = "script.chunk-bytes";
pub const SCRIPT_STAT_DIGITS: &str = "script.stat-digits";
pub const SCRIPT_THREAD_MAILBOX: &str = "script.thread-mailbox";
pub const SCRIPT_COMMAND_QUEUE: &str = "script.command-queue";
pub const SCRIPT_SLEEP_HEAP: &str = "script.sleep-heap";
pub const SCRIPT_RUN_QUEUE: &str = "script.run-queue";
pub const SCRIPT_REZZED: &str = "script.rezzed";
pub const SCRIPT_REGION_HELD: &str = "script.region-held";
pub const SCRIPT_LANE_EVENTS: &str = "script.lane-events";
pub const SCRIPT_LANE_ANSWER_BYTES: &str = "script.lane-answer-bytes";
pub const SCRIPT_LANE_EVENT_BYTES: &str = "script.lane-event-bytes";
pub const SCRIPT_LANE_JOIN: &str = "script.lane-join";
pub const SCRIPT_REZ_REQUESTS: &str = "script.rez-requests";
pub const SCRIPT_QUANTA_RESUMES: &str = "script.quanta-resumes";
pub const SCRIPT_REFUSAL_REASON_BYTES: &str = "script.refusal-reason-bytes";
/// The frame's cast-refusal log throttle state (`script.cast-refused-logs`,
/// Q471): one entry per script session whose `llCastRay` was refused, the
/// pin's `CountRefusedCastRay` counters. The map clears at this bound rather
/// than grow with retired sessions, and every clear is reported here.
pub const SCRIPT_CAST_REFUSED_LOGS: &str = "script.cast-refused-logs";
pub const SCRIPT_CONFORMANCE_RESULT: &str = "script.conformance-result";
pub const SCRIPT_CONFORMANCE_NAME: &str = "script.conformance-name";
pub const SCRIPT_CONFORMANCE_RUN_MILLISECONDS: &str = "script.conformance-run-milliseconds";
pub const SCRIPT_CONFORMANCE_MEMORY_BYTES: &str = "script.conformance-memory-bytes";
pub const SCRIPT_CONFORMANCE_RECURSION_DEPTH: &str = "script.conformance-recursion-depth";
pub const SCRIPT_SAY_LIST: &str = "script.say-list";
pub const SCRIPT_REPLACE_CHARS: &str = "script.replace-chars";
pub const SCRIPT_RSA_KEY_BYTES: &str = "script.rsa-key-bytes";
pub const SCRIPT_RSA_KEY_BITS: &str = "script.rsa-key-bits";
pub const SCRIPT_CHAT_BYTES: &str = "script.chat-bytes";
pub const SCRIPT_CHAT_NAME: &str = "script.chat-name";
/// The characters `llRegionSay`'s message may carry (Q365): the pin's
/// `MaxRegionSayCharacters` (`LSLSystemAPI.cs` 1564 at Pin10), which
/// `CapCharacters` (1585-1591) cuts the text to before it speaks
/// `ChatTypeEnum.Region`. That cut counts UTF-16 code units and not bytes, so
/// it is a different bound from `script.chat-bytes` and a text of supplementary
/// characters reaches a different length under each. Ferroan reports the
/// truncate; the pin cuts silently.
pub const SCRIPT_REGION_SAY_CHARACTERS: &str = "script.region-say-characters";
/// The bytes `llInstantMessage`'s message may carry (Q369): the pin's
/// `MaxInstantMessageBytes` (1713), which `CapInstantMessage` (1723) cuts to
/// through `CapUtf8Bytes` (1573-1582) at Pin10, dropping a split multibyte
/// character whole. Ferroan reports the truncate; the pin cuts silently.
pub const SCRIPT_INSTANT_MESSAGE_BYTES: &str = "script.instant-message-bytes";
/// The bytes `llInstantMessage`'s binary bucket may carry (Q369):
/// `Util.StringToBytes256` of the body's `Region/x/y/z` text (`Util.cs`
/// 2880-2883 at Pin10), which is `Utils.StringToBytes(str, 255)` in OpenMetaverse
/// and so outside the pin; the crate's port of that conversion counts the
/// terminator inside the 255. Ferroan reports the truncate; the pin's conversion
/// is silent.
pub const SCRIPT_INSTANT_MESSAGE_BUCKET: &str = "script.instant-message-bucket";
pub const SCRIPT_EVENT_QUEUE: &str = "script.event-queue";
pub const SCRIPT_EVENT_RETAIN: &str = "script.event-retain";
pub const SCRIPT_OTHER_ANSWER: &str = "script.other-answer";
pub const SCRIPT_LISTEN_PER_SCRIPT: &str = "script.listen-per-script";
pub const SCRIPT_LISTEN_PER_REGION: &str = "script.listen-per-region";
pub const SCRIPT_LISTEN_RATE: &str = "script.listen-rate";
pub const SCRIPT_LISTEN_FILTER_BYTES: &str = "script.listen-filter-bytes";
pub const SCRIPT_LISTEN_TEXT_BYTES: &str = "script.listen-text-bytes";
/// The bytes a posted `remote_data` event's texts may carry (Q443): the
/// channel and the message id under the scene-call key cap's number, the
/// data under the module's own member-value cap. Ferroan's own bound — the
/// pin's pump passes all three uncapped — refused before the copy.
pub const SCRIPT_REMOTE_DATA_POST: &str = "script.remote-data-post-bytes";
/// The bytes a posted `dataserver` event's answer text may carry (Q375).
/// Ferroan's own bound — the pin's fan-out posts the answer's text whole
/// (`PhloxEngine.cs` 2137-2163 at Pin10) — refused before the command
/// queues: 1 MiB, above sixteen times the largest line a region's notecard
/// reader answers (`NotecardLineReadCharsMax`'s 65,535 cap) and every
/// count answer and EOF marker, so only a segment of a card whose single
/// line runs past the bound is refused where the pin would carry it whole.
pub const SCRIPT_DATASERVER_POST: &str = "script.dataserver-post-bytes";
/// The bytes a posted `link_message` event's `str` may carry (Q243): the
/// script-chunk buffer bound, the same number `script.chunk-bytes` uses for
/// the script-supplied text another boundary copies. Ferroan's own bound —
/// the pin's `llMessageLinked` caps no text — refused before the copy.
pub const SCRIPT_LINK_MESSAGE_POST: &str = "script.link-message-bytes";
/// The bytes a posted `email` event's four texts may carry together (Q273a):
/// the time, the sender, the subject and the message. Ferroan's own bound — the
/// pin's `llGetNextEmail` passes all four uncapped (`LSLSystemAPI.cs`
/// 15461-15470) — refused before any session's queue is touched, and the mail
/// is dropped rather than cut.
pub const SCRIPT_EMAIL_POST: &str = "script.email-post-bytes";
pub const SCRIPT_START_SAYS: &str = "script.start-says";
pub const SCRIPT_START_CHAT_QUEUE: &str = "script.start-chat-queue";
pub const SCRIPT_REGION_START_SLICES: &str = "script.region-start-slices";
pub const SCRIPT_JSON_DEPTH: &str = "script.json-depth";
pub const SCRIPT_JSON_BYTES: &str = "script.json-bytes";
pub const SCRIPT_FORMAT_BYTES: &str = "script.format-bytes";
pub const SCRIPT_SNAPSHOT_BYTES: &str = "script.snapshot-bytes";
pub const SCRIPT_SNAPSHOT_PARSE_BYTES: &str = "script.snapshot-parse-bytes";
pub const SCRIPT_SNAPSHOT_DEPTH: &str = "script.snapshot-depth";
/// The bytes one `<Variables>` state document may carry (Q247).
pub const SCRIPT_DOCUMENT_BYTES: &str = "script.document-bytes";
/// The element nesting depth one `<Variables>` state document may carry
/// (Q247).
pub const SCRIPT_DOCUMENT_DEPTH: &str = "script.document-depth";
pub const SCRIPT_STATE_BYTES: &str = "script.state-bytes";
pub const SCRIPT_ASSET_BYTES: &str = "script.asset-bytes";
/// The bytes one scene-call list argument carries (Q432c): sixty-four per
/// element — the wire width of one `FerroanSceneElement` — plus every text
/// element's bytes, charged before the boundary copies any of it.
pub const SCRIPT_SCENE_LIST_BYTES: &str = "script.scene-list-bytes";
/// The nesting depth one scene-call list may carry (Q432c).
pub const SCRIPT_SCENE_LIST_DEPTH: &str = "script.scene-list-depth";
/// The bytes one scene-call key argument may carry (Q432c).
pub const SCRIPT_SCENE_KEY_BYTES: &str = "script.scene-key-bytes";
/// The memory limit one restored payload may carry: the engine default,
/// 131,072 bytes (`kDefaultMemoryLimit` at the pinned slua).
pub const SCRIPT_RESTORED_MEMORY: &str = "script.restored-memory";
pub const SCRIPT_PERMS_SESSIONS: &str = "script.perms-sessions";
pub const SCRIPT_PERMS_SAYS: &str = "script.perms-says";
pub const SCRIPT_PERMS_EVENTS: &str = "script.perms-events";
pub const SCRIPT_PERMS_KEY: &str = "script.perms-key";
pub const SCRIPT_PERMS_SLICES: &str = "script.perms-slices";
pub const SCRIPT_MIN_DELAY_EVENTS: &str = "script.min-delay-events";
pub const SCRIPT_MEMORY_GROW: &str = "script.memory-grow";
pub const SCRIPT_CLOCK_FINITE: &str = "script.clock-finite";
/// `http_request` posts the URL calls queue for a region-start session
/// (P4.F3.9): the pin's per-script event depth the posts wait behind.
pub const SCRIPT_URL_EVENTS: &str = "script.url-events";
/// The engine's answer buffers for one URL call (P4.F3.9): the key, the
/// status word and the event body the module's post carries.
pub const SCRIPT_URL_ANSWER: &str = "script.url-answer";
/// The detect records one touch or collision post may carry (Q272):
/// Ferroan's own per-event count bound and the text cap on each record's
/// key, owner, group and name, refused before the copy.
pub const SCRIPT_OBJECT_POST_DETECT: &str = "script.object-post-detect";
/// The entries one held session's posted-object-event log keeps (Q272):
/// the recording's readback of what its touch and collision events became.
pub const SCRIPT_POSTED_EVENTS: &str = "script.posted-events";
/// Binary operations the `script-fuzz` eval case will run in one chunk.
pub const SCRIPT_EVAL_OPS: &str = "script.eval-ops";
/// Octaves `osPerlinNoise2D` runs for one call (Q345).
pub const SCRIPT_PERLIN_OCTAVES: &str = "script.perlin-octaves";

/// UTF-16 code units in an `iwParseString2List` source.
pub const SCRIPT_PARSE_SOURCE_UNITS: &str = "script.parse-source-units";
/// Total entries in the three `iwParseString2List` list arguments.
pub const SCRIPT_PARSE_LIST_ENTRIES: &str = "script.parse-list-entries";
/// Running UTF-16 units of the delimiter texts built from those lists.
pub const SCRIPT_PARSE_DELIMITER_UNITS: &str = "script.parse-delimiter-units";
/// Entries in the `iwParseString2List` result list.
pub const SCRIPT_PARSE_RESULT_ITEMS: &str = "script.parse-result-items";
/// Code points the `iwParseString2List` delimiter searches decode or compare in one call.
pub const SCRIPT_PARSE_SEARCH_STEPS: &str = "script.parse-search-steps";
/// Code points one `iwMatchString` culture-aware comparison decodes or compares.
pub const SCRIPT_MATCH_SEARCH_STEPS: &str = "script.match-search-steps";
/// Bytes one of the four regex calls' incoming subject, pattern or replacement may hold.
pub const SCRIPT_REGEX_BYTES: &str = "script.regex-bytes";
/// Bytes a regex call's kill text may hold before the shim's fixed error buffer
/// cuts it; the cut reports with the observed length.
pub const SCRIPT_REGEX_KILL_BYTES: &str = "script.regex-kill-bytes";
/// Estimated heap bytes a list match and edit result may hold.
pub const SCRIPT_LISTEDIT_HEAP_BYTES: &str = "script.listedit-heap-bytes";
pub const SCRIPT_REGION_PUMP_PASSES: &str = "script.region-pump-passes";
pub const SCRIPT_REGION_PUMP_DRIVES: &str = "script.region-pump-drives";

/// Entries in the source list one `llListSort` or `llSortListStrided` call sorts.
pub const SCRIPT_SORT_ITEMS: &str = "script.sort-items";

/// Pin9 viewer-upload hull count and points per hull.
pub const PHYSICS_ASSET_HULL_LIMIT: &str = "physics.asset-hull-limit";

/// Handle slots in the shape table: the 24-bit handle format's slot space.
pub const PHYSICS_SHAPE_SLOTS: &str = "physics.shape-slots";
/// Distinct assets with prims waiting on their mesh (`JoltScene._meshAssetWaiting`).
pub const PHYSICS_MESH_ASSET_WAITING: &str = "physics.mesh-asset-waiting";

/// Distinct failed assets the mesh-asset cache remembers (`JoltScene._meshAssetFailedAt`).
pub const PHYSICS_MESH_ASSET_FAILED: &str = "physics.mesh-asset-failed";

/// Step force providers one scene may attach: the box slots, the body cap
/// less the terrain's. C#'s provider list does not cap
/// (`JoltPhysicsBackend.StepProviders.cs` 57); Ferroan bounds it before it
/// grows, at the cap a region's body count already stops at.
pub const PHYSICS_STEP_PROVIDERS: &str = "physics.step-providers";

/// Bytes in one include-glob pattern.
pub const CONFIG_GLOB_PATTERN: &str = "config.glob-pattern";

/// Paths kept from one include glob: the matching files, and the matching
/// directories at one level.
pub const CONFIG_GLOB_MATCHES: &str = "config.glob-matches";

/// Bytes in one substituted configuration value.
pub const CONFIG_EXPAND_BYTES: &str = "config.expand-bytes";

/// Bytes of scan and substitution work one `Config::expand` pass may spend.
/// The charge is on the scan, taken before the two searches run, so a value
/// carrying no token is charged its whole length once.
pub const CONFIG_EXPAND_WORK: &str = "config.expand-work";

/// Bytes in one INI file, and in the text one substitution pass holds.
pub const CONFIG_INI_BYTES: &str = "config.ini-bytes";
/// Sections one parsed INI file holds, and the sections one merged configuration
/// holds.
pub const CONFIG_SECTIONS: &str = "config.sections";
/// Keys in one section of one parsed INI file, and in one section of one merged
/// configuration.
pub const CONFIG_KEYS: &str = "config.keys";
/// Substitution steps one value may take before the pass gives up on it.
pub const CONFIG_EXPAND_STEPS: &str = "config.expand-steps";
/// Distinct files one configuration load reads, master and includes together.
pub const CONFIG_INCLUDE_FILES: &str = "config.include-files";

/// Bytes in one `*.migrations` resource read from a directory.
pub const DB_MIGRATION_FILE_BYTES: &str = "db.migration-file-bytes";
/// Bytes one directory scan of `*.migrations` resources reads in total.
pub const DB_MIGRATION_TOTAL_BYTES: &str = "db.migration-total-bytes";

/// Bytes in one OSSL gate function name.
pub const OSSL_FUNCTION_BYTES: &str = "ossl.function-bytes";

/// Per-function entries the OSSL gate caches.
pub const OSSL_FUNCTIONS: &str = "ossl.functions";

/// Comma entries one OSSL `Allow_` or `Creators_` line may hold.
pub const OSSL_LIST_ENTRIES: &str = "ossl.list-entries";

/// Bytes in one stored offline IM `Message` column that `METHOD=GET` reads back.
pub const OFFLINEIM_MESSAGE_BYTES: &str = "offlineim.message-bytes";
/// Rows one offline IM principal holds when `METHOD=GET` reads the set.
pub const OFFLINEIM_ROWS: &str = "offlineim.rows";
/// Stored bytes one `METHOD=GET` returns for one offline IM principal.
pub const OFFLINEIM_GET_BYTES: &str = "offlineim.get-bytes";

/// Rows in one Robust Experience store read.
pub const EXPERIENCE_LIST_ROWS: &str = "experience.list-rows";
/// Regions held by the Null regions provider per process.
pub const REGIONS_NULL_REGIONS: &str = "regions.null-regions";

/// Rows one regions lookup may return.
pub const REGIONS_RESULTS: &str = "regions.results";

/// Additional fields on one regions row.
pub const REGIONS_FIELDS: &str = "regions.fields";

/// Bytes in one regions row: its name, ids, field keys and field values.
pub const REGIONS_ROW_BYTES: &str = "regions.row-bytes";

/// Column entries one PostgreSQL regions realm's field-type map holds.
pub const REGIONS_FIELD_TYPES: &str = "regions.field-types";

/// Bytes in one draw command's extra-parameters string.
pub const DRAW_PARAMS_BYTES: &str = "modules.draw-params-bytes";

/// Bytes in one image body a dynamic texture's `Image` command fetches.
pub const IMAGE_FETCHED_BYTES: &str = "modules.image-fetched-bytes";

/// The largest edge of one image a dynamic texture's `Image` command decodes.
pub const IMAGE_DIMENSION: &str = "modules.image-dimension";

/// Bytes in the URL one image fetch is asked for.
pub const IMAGE_URL_BYTES: &str = "modules.image-url-bytes";

/// Local dynamic-texture assets one region keeps for its viewers' texture
/// reads.
pub const DYNAMIC_LOCAL_ASSETS: &str = "region.dynamic-assets";

/// Dynamic-texture updaters one region keeps registered.
pub const DYNAMIC_UPDATERS: &str = "region.dynamic-updaters";

/// Samples in one bitmap a vector draw encodes to a JPEG 2000 codestream.
pub const VECTOR_CODESTREAM_SAMPLES: &str = "modules.vector-codestream-samples";

/// Pixels in one glyph's coverage pixmap a vector draw's text rasterises.
pub const VECTOR_GLYPH_SAMPLES: &str = "modules.vector-glyph-samples";

/// Entries the dynamic-texture reuse cache holds.
pub const DYNAMIC_TEXTURE_CACHE_ENTRIES: &str = "modules.dynamic-texture-cache-entries";

/// Wind volumes alive at one time in one region.
pub const WIND_VOLUMES_REGION: &str = "wind.volumes-region";

/// Wind volumes alive at one time that one creating object holds.
pub const WIND_VOLUMES_OBJECT: &str = "wind.volumes-object";

/// The horizontal radius of one wind volume, in metres, and for a sphere its
/// radius. A refusal reports whole metres: the cap rounds down and the refused
/// radius rounds up, so the pair always reads as the radius past the cap.
pub const WIND_VOLUME_RADIUS: &str = "wind.volume-radius";

/// The vertical extent of one cylindrical wind volume, in metres, reported in
/// whole metres under the same rule as `wind.volume-radius`.
pub const WIND_VOLUME_HEIGHT: &str = "wind.volume-height";

/// The longest velocity one wind volume may be given, in metres per second, and
/// the clamp on the sum of all volumes at a point, reported in whole metres per
/// second under the same rule as `wind.volume-radius`.
pub const WIND_VOLUME_SPEED: &str = "wind.volume-speed";

/// The longest lifetime one wind volume may be given, in seconds, reported in
/// whole seconds under the same rule as `wind.volume-radius`.
pub const WIND_VOLUME_LIFETIME: &str = "wind.volume-lifetime";

/// Wall seconds one profiles oracle call may take. The cross-read runs the
/// pinned plugin as a child and waits for it; a child that never answers is
/// killed and the wait reported under this id rather than hanging the suite.
pub const PROFILES_ORACLE_WALL: &str = "profiles.oracle-wall";

/// Rows one profiles list read keeps.
pub const PROFILES_ROWS: &str = "profiles.rows";

/// Text bytes one profiles list read keeps.
pub const PROFILES_ROW_BYTES: &str = "profiles.row-bytes";

/// Bytes one JSON-RPC profiles request body may carry.
pub const PROFILES_RPC_BYTES: &str = "profiles.rpc-bytes";

/// Nesting depth one JSON-RPC profiles request body may reach.
pub const PROFILES_RPC_DEPTH: &str = "profiles.rpc-depth";

/// Bytes one `[LoginService] MessageUrl` welcome download keeps
/// (`LLLoginService.cs` 174–193 at Pin10). A body past it is refused and the
/// configured `WelcomeMessage` answers in its place, the same way a failed
/// download does. [D249](../../../docs/DECISIONS.md).
pub const LOGIN_WELCOME_BYTES: &str = "login.welcome-bytes";

/// Bytes one of the four access-control texts may hold — `AllowedClients`,
/// `DeniedClients`, `DeniedMacs` and `DeniedID0s` (`LLLoginService.cs`
/// 142–172). Each key is bounded on its own and the four are not summed; a
/// longer value is refused at startup with a warning and this report.
/// [D249](../../../docs/DECISIONS.md).
pub const LOGIN_ACCESS_CONTROL_BYTES: &str = "login.access-control-bytes";

/// Bytes one region's `grid_instant_message` god-kill reply may hold
/// (`InstantMessageServiceConnector.cs` 48–77 at Pin10). The reply decides
/// nothing — the pin ignores the send result at `LLLoginService.cs` 1270 — so
/// a refusal stops the wait and the login proceeds. [D249](../../../docs/DECISIONS.md).
pub const LOGIN_GOD_KILL_REPLY_BYTES: &str = "login.god-kill-reply-bytes";

/// Bytes one launch reply may hold — the region's `QueryAccess` answer
/// (`SimulationServiceConnector.cs` 300–443 at Pin10) or its `CreateAgent`
/// answer (109–174). The pin parses both at any size; Ferroan bounds the body
/// read at 64 KiB and reports the refusal under this id, so a dead or hostile
/// `ServerURI` cannot make the login buffer an unbounded reply. [D249](../../../docs/DECISIONS.md).
pub const LOGIN_LAUNCH_REPLY_BYTES: &str = "login.launch-reply-bytes";

/// The relaunch attempts one login may make in total — the primary `CreateAgent`
/// launch plus up to seven fallback relaunches (`LLLoginService.cs` 990–1012 at
/// Pin10). The pin walks the grid database's fallback list uncapped and each
/// attempt can block the full 30 s timeout, so Ferroan stops the loop at eight
/// attempts and reports the stop under this id; the login then answers through
/// the launch-failure path as the pin's exhausted loop does. [D249](../../../docs/DECISIONS.md).
pub const LOGIN_LAUNCH_ATTEMPTS: &str = "login.launch-attempts";

/// Bytes the `[LoginService]` section snapshot may hold in total — every key
/// and value the section carries (`LLLoginService.cs` 1115's per-login
/// `GetKeys()` read at Pin10, taken once at startup and walked by the
/// launch's `SRV_` merge). The pin walks the section's keys at any size;
/// Ferroan bounds what it retains, measuring as it collects so the overflow
/// is never retained, and reports a refusal under this id. [D249](../../../docs/DECISIONS.md).
pub const LOGIN_SECTION_BYTES: &str = "login.section-bytes";

/// Bytes in one remote-admin XML-RPC request body.
pub const REMOTE_ADMIN_REQUEST_BODY: &str = "remote-admin.request-body";

/// The LSL script seeds one agent-inventory rez may start
/// (`region.rez-script-seeds`, Q450b). The pin's door starts every LSL item
/// the rezzed object's task inventory carries (`CreateScriptInstances`,
/// `InventoryAccessModule.cs` 1114) and caps nothing: `object.task-items`
/// allows 10,000 items per part and one rez can build a linkset, so one rez
/// packet can otherwise drive one asset fetch and one script session per
/// item on the region's single rez worker. Ferroan starts the seeds in the
/// object's inventory order past 256 — the count `inventory.fetch-items`
/// puts on one inventory answer's items — and refuses the rest under this
/// id; the rez itself and the consumed item's delete are not the bound's to
/// refuse. Charged before the first fetch, under the route `rez-seeds`.
pub const REGION_REZ_SCRIPT_SEEDS: &str = "region.rez-script-seeds";

/// Bytes one Xfer upload's file name may carry (`xfer-upload.name-bytes`,
/// Q736). The pin's `EstateTerrainXferHandler` takes whatever name the estate
/// tool typed and puts the whole of it in the `RequestXfer` it asks with
/// (`EstateTerrainXferHandler.cs` 62, 81 at Pin10), with no bound; the name
/// is not charged against the upload's byte ceiling, it only decides how
/// wide the ask's `Filename` field is — the field `Utils.StringToBytes`
/// fills is at most the name's byte length plus one, and its one length
/// byte cannot carry past 255.
pub const XFER_UPLOAD_NAME_BYTES: &str = "xfer-upload.name-bytes";

/// The largest file-size ceiling one Xfer upload may be begun with
/// (`xfer-upload.max-bytes`, Q736). The pin bounds the file by the maximum
/// its caller passes (`EstateTerrainXferHandler.cs` 51, 117, 122-123) and
/// that caller's own figure comes from region settings, so a mis-read one
/// would ask for an unbounded buffer with no ceiling over it. Ferroan puts
/// a ceiling over the caller's figure; the bytes an upload assembles are
/// then charged against it as the packets arrive (122-123).
pub const XFER_UPLOAD_MAX_BYTES: &str = "xfer-upload.max-bytes";

/// The largest codestream `cargo xtask sculpt-j2k` reads
/// (`sculpt-j2k.codestream-bytes`, Q140). The command decodes JPEG 2000
/// codestreams from two places outside the process: the pinned checkout's
/// stock `TexturesAssetSet`, and the codestreams its own oracle step wrote
/// into a scratch directory. Neither length is trusted before the bytes are
/// read, so a file's size is checked against this ceiling first and a file
/// over it fails the run. The pin's largest stock texture is 45,583 bytes and
/// the three preset codestreams run to 4,117, so the ceiling sits far above
/// anything the command measures: it refuses a file that grew, and is not a
/// target. No C# counterpart — the pin's `Meshmerizer` hands a sculpt
/// codestream's bytes to CoreJ2K with no length bound of its own — though the
/// oracle project this command runs carries the same 64 MiB figure for its
/// own input.
pub const SCULPT_J2K_CODESTREAM_BYTES: &str = "sculpt-j2k.codestream-bytes";

/// The largest number of stock textures `cargo xtask sculpt-j2k` decodes in
/// one run (`sculpt-j2k.stock-files`, Q140). The pin ships 51 under
/// `TexturesAssetSet`. The command refuses a directory that grew past the
/// ceiling rather than decoding a prefix of it, so a pin that adds textures
/// fails the run instead of silently narrowing the record it commits. No C#
/// counterpart: the pin decodes whatever the asset set holds.
pub const SCULPT_J2K_STOCK_FILES: &str = "sculpt-j2k.stock-files";

/// The largest canvas one codestream may declare, in samples
/// (`sculpt-j2k.canvas-samples`, Q140). `cargo xtask sculpt-j2k` builds
/// `pnj2k`'s limits from the same probe that reports the declared geometry, so
/// that limit refuses nothing on its own and the declared size bounds no
/// allocation at all: a stream declaring a large canvas inside the 64 MiB
/// compressed ceiling would drive the decoder to allocate far more than the
/// ceiling suggests. This ceiling is checked against the probe before the parse
/// allocates, and the decoded plane is the canvas by three or four components,
/// so 16,777,216 samples bounds the allocation at 64 MiB. The row's largest
/// stream is 512x512 and a sculpt map is 64x64. The pin has no counterpart,
/// handing the bytes to CoreJ2K with no ceiling on what they declare, and the
/// oracle now carries the same ceiling at the same point on its side: it reads
/// the SIZ geometry out of the codestream header and refuses before
/// `J2kImage.FromBytes` can allocate, because a ceiling applied to a bitmap the
/// decoder has already produced bounds the tool's own planes and not the
/// allocation that bitmap came from.
pub const SCULPT_J2K_CANVAS_SAMPLES: &str = "sculpt-j2k.canvas-samples";
