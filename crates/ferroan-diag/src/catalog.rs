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
pub const UDP_CIRCUIT_INBOX: &str = "udp.circuit-inbox";
pub const UDP_PENDING_LOGINS: &str = "udp.pending-logins";
pub const UDP_PENDING_LOGIN_BURST: &str = "udp.pending-login-burst";
pub const UDP_DATAGRAM: &str = "udp.datagram";
pub const UDP_ZERO_EXPANSION: &str = "udp.zero-expansion";
pub const UDP_PENDING_TELEPORTS: &str = "udp.pending-teleports";
pub const UDP_DEREZ_TRANSACTIONS: &str = "udp.derez-transactions";
pub const UDP_IMAGE_SEQUENCES: &str = "udp.image-sequences";
pub const UDP_WEARABLES_PENDING: &str = "udp.wearables-pending";
pub const UDP_UNACKED: &str = "udp.unacked";
pub const UDP_RETRIES: &str = "udp.retries";
pub const CLIENT_CHAT_QUEUE: &str = "client.chat-queue";
pub const CLIENT_GROUP_UPDATES: &str = "client.group-updates";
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
/// The deferred-link buffer one IAR load retains.
pub const IAR_LINK_BYTES: &str = "iar.link-bytes";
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
pub const EXTRA_BYTES: &str = "extra.bytes";
pub const REDACT_SECRETS: &str = "log.redact-secrets";
pub const LOG_RECORD_BYTES: &str = "log.record-bytes";
pub const CONSOLE_SESSIONS: &str = "console.sessions";
pub const TERRAIN_EDGE: &str = "terrain.edge";
pub const TERRAIN_BLOB: &str = "terrain.blob";
pub const PHYSICS_CONTACTS: &str = "physics.contacts";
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
pub const REGION_CHILD_DESTINATIONS: &str = "region.child-destinations";
pub const REGION_CHILD_NOTICES: &str = "region.child-notices";
pub const REGION_CHILD_ADMISSIONS: &str = "region.child-admissions";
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
pub const REGION_PARCEL_ACCESS: &str = "region.parcel-access";
pub const REGION_PARCEL_BYTES: &str = "region.parcel-bytes";
pub const REGION_OBJECTS: &str = "region.objects";
pub const REGION_TAKE_JOBS: &str = "region.take-jobs";
/// Buy jobs the frame's queue holds (`region.buy-jobs`, Q711). One job is one
/// admitted `ObjectBuy` block whose sale type sends the item to the inventory
/// or asset services (a Copy or a Contents buy); an Original buy never queues.
pub const REGION_BUY_JOBS: &str = "region.buy-jobs";
pub const REGION_CROSS_JOBS: &str = "region.cross-jobs";
pub const REGION_CROSS_POST_BYTES: &str = "region.cross-post-bytes";
pub const REGION_INVENTORY_REZ_JOBS: &str = "region.inventory-rez-jobs";
pub const REGION_GIVE_JOBS: &str = "region.give-jobs";
pub const REGION_UNREADABLE_PRIMS: &str = "region.unreadable-prims";
pub const REGION_BACKUP_FRAMES: &str = "region.backup-frames";
pub const REGION_LINKSET_PRIMS: &str = "region.linkset-prims";
/// Most bytes a `prims.linksetdata` cell can carry and still load into a
/// store (Q667).
pub const REGION_LINKSET_COLUMN_BYTES: &str = "region.linkset-column-bytes";
/// Maximum root and child prims retained for one linkset (D42).
pub const MAX_LINKSET_PRIMS: u64 = 10_000;
pub const OBJECT_COALESCED_PRIMS: &str = "object.coalesced-prims";
pub const OBJECT_UPDATE_FIELD: &str = "object.update-field";
pub const OBJECT_XML_BYTES: &str = "object.xml-bytes";
pub const OBJECT_TASK_ITEMS: &str = "object.task-items";
pub const OBJECT_MATERIAL_NOTATION_BYTES: &str = "object.material-notation-bytes";
pub const OBJECT_CREATE_UPDATE_TEXT: &str = "object.create-update-text";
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
/// Entries one damage batch may hold (`region.damage-batch`, Q572). The pin's
/// `ApplyDamage` takes a `List<DamageEntry>` with no cap; the only batches it
/// builds are the physics frame's, one entry per contact, which
/// `JoltScene._contactBufMax` caps.
pub const REGION_DAMAGE_BATCH: &str = "region.damage-batch";
/// Appearance save jobs the frame has made due and the region's save worker
/// has not taken yet (`region.appearance-saves`).
pub const REGION_APPEARANCE_SAVES: &str = "region.appearance-saves";
pub const REGION_AGENT_ANIMATIONS: &str = "region.agent-animations";
pub const REGION_NAME_LOOKUPS: &str = "region.name-lookups";
pub const REGION_NAME_CIRCUIT_LOOKUPS: &str = "region.name-circuit-lookups";
pub const REGION_NAME_CACHE: &str = "region.name-cache";
pub const REGION_NAME_REPLIES: &str = "region.name-replies";
pub const PRESENCE_AGENT_IDS: &str = "presence.agent-ids";
pub const PRESENCE_CACHE: &str = "presence.cache-entries";
pub const PRESENCE_NULL_SESSIONS: &str = "presence.null-sessions";
pub const PRESENCE_FIELDS: &str = "presence.fields";
pub const PRESENCE_ROW_BYTES: &str = "presence.row-bytes";
pub const PRESENCE_RESULTS: &str = "presence.results";
pub const GRIDUSER_CACHE_ENTRIES: &str = "griduser.cache-entries";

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
pub const PARCEL_TEXT: &str = "parcel.text";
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
pub const SCRIPT_CONFORMANCE_RESULT: &str = "script.conformance-result";
pub const SCRIPT_CONFORMANCE_NAME: &str = "script.conformance-name";
pub const SCRIPT_CONFORMANCE_RUN_MILLISECONDS: &str = "script.conformance-run-milliseconds";
pub const SCRIPT_CONFORMANCE_MEMORY_BYTES: &str = "script.conformance-memory-bytes";
pub const SCRIPT_CONFORMANCE_RECURSION_DEPTH: &str = "script.conformance-recursion-depth";
pub const SCRIPT_SAY_LIST: &str = "script.say-list";
pub const SCRIPT_REPLACE_CHARS: &str = "script.replace-chars";
pub const SCRIPT_CHAT_BYTES: &str = "script.chat-bytes";
pub const SCRIPT_CHAT_NAME: &str = "script.chat-name";
pub const SCRIPT_EVENT_QUEUE: &str = "script.event-queue";
pub const SCRIPT_EVENT_RETAIN: &str = "script.event-retain";
pub const SCRIPT_OTHER_ANSWER: &str = "script.other-answer";
pub const SCRIPT_START_SAYS: &str = "script.start-says";
pub const SCRIPT_START_CHAT_QUEUE: &str = "script.start-chat-queue";
pub const SCRIPT_REGION_START_SLICES: &str = "script.region-start-slices";
pub const SCRIPT_JSON_DEPTH: &str = "script.json-depth";
pub const SCRIPT_JSON_BYTES: &str = "script.json-bytes";
pub const SCRIPT_FORMAT_BYTES: &str = "script.format-bytes";
pub const SCRIPT_SNAPSHOT_BYTES: &str = "script.snapshot-bytes";
pub const SCRIPT_SNAPSHOT_PARSE_BYTES: &str = "script.snapshot-parse-bytes";
pub const SCRIPT_SNAPSHOT_DEPTH: &str = "script.snapshot-depth";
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
pub const SCRIPT_MEMORY_GROW: &str = "script.memory-grow";
pub const SCRIPT_CLOCK_FINITE: &str = "script.clock-finite";
/// Binary operations the `script-fuzz` eval case will run in one chunk.
pub const SCRIPT_EVAL_OPS: &str = "script.eval-ops";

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
/// Estimated heap bytes a list match and edit result may hold.
pub const SCRIPT_LISTEDIT_HEAP_BYTES: &str = "script.listedit-heap-bytes";
pub const SCRIPT_REGION_PUMP_PASSES: &str = "script.region-pump-passes";
pub const SCRIPT_REGION_PUMP_DRIVES: &str = "script.region-pump-drives";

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

/// Rows one profiles list read keeps.
pub const PROFILES_ROWS: &str = "profiles.rows";

/// Text bytes one profiles list read keeps.
pub const PROFILES_ROW_BYTES: &str = "profiles.row-bytes";
