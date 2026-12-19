// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The login wire layer: `LLLoginServiceInConnector`'s registrations,
//! `LLLoginHandlers`' three handlers, `LLFailedLoginResponse`'s eight failed
//! replies (P1.13a, Q36a), the sections a successful reply carries (P1.13e,
//! Q36e), the reply's two key sets, its buddy list and both serializers
//! (P1.13f, Q36f), and the avatar fetch, the agent launch and the circuit
//! (P1.13d, Q36d).
//!
//! The pin's sources, at
//! OpenSim-NGC/OpenSim-Tranquillity @
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`:
//!
//! - `Source/OpenSim.Server.Handlers/Login/LLLoginServiceInConnector.cs`
//!   (63–114): the `[LoginService]` section, the `HasProxy` flag, the DoS
//!   options it reads and leaves inert, and the three registrations.
//! - `Source/OpenSim.Server.Handlers/Login/LLLoginHandlers.cs` (55–306):
//!   the handlers, the two failed replies and the credential rule.
//! - `Source/OpenSim.Services.LLLoginService/LLLoginResponse.cs` (45–115):
//!   the eight static failed replies and both serializers.
//! - `Source/OpenSim.Services.LLLoginService/LLLoginResponse.cs` (206–214,
//!   238–489, 796–857) with `CapsUtil.cs` (41–45), `Constants.cs` (35, 84–85)
//!   and `Util.cs` (450–453): the reply's sections — the defaults, inventory,
//!   library, home, region, seed and DST — which [`response`] assembles
//!   (P1.13e, Q36e).
//! - `Source/OpenSim.Services.LLLoginService/LLLoginResponse.cs` (492–610,
//!   612–732, 734–754, 756–774, 777–794, 1162–1209) with `Util.cs`
//!   (1181–1193, 4333–4340): the reply's two key sets, `ArrayListToOSDArray`,
//!   `WrapOSDMap`, the classified and ui-config hashes and the buddy list,
//!   which [`keys`] and [`buddy`] hold (P1.13f, Q36f).
//! - `Source/OpenSim.Services.LLLoginService/LLLoginService.cs` (656–689): the
//!   friends fetch, the welcome message's `<USERNAME>` replacement, the
//!   gestures read and the response construction, which [`response::build`]
//!   and [`response::welcome_message`] follow (P1.13f, Q36f).
//! - `Source/OpenSim.Services.LLLoginService/LLLoginService.cs` (103–235,
//!   303–352, 376–522, 691–696, 1173–1226, 1234–1240, 1242–1276) with
//!   `Util.cs` (2154–2174) and `WebUtil.cs` (283–302, 333–349): the
//!   constructor's reads, `SetLevel`, the admission and its exception path,
//!   the console commands, `OnlineFlagIsStale` and `SendAgentGodKillToRegion`,
//!   which [`startup`], [`native`] and [`god_kill`] hold (P1.13b, Q36b).
//! - `Source/OpenSim.Services.Connectors/InstantMessage/InstantMessageServiceConnector.cs`
//!   (48–77, 84–114) with `Constants.cs` (88–89): the god-kill's POST and its
//!   `grid_instant_message` field list, which [`god_kill`] writes
//!   (P1.13b, Q36b).
//! - `Source/OpenSim.Services.LLLoginService/LLLoginService.cs` (524–628,
//!   699–914) with `Constants.cs` (109–154), `Culture.cs` (86–89) and
//!   `Util.cs` (450–453): the inventory gate, the HG suitcase (recorded only,
//!   P1.14's), the skeleton fetch, the presence `LoginAgent`, the home region
//!   and the fabricated record, the destination call and its null path, the
//!   `Godlike` join, `URIRegex`, `FindDestination` and `FindAlternativeRegion`,
//!   which [`native`]'s continuation holds (P1.13c, Q36c).
//! - `Source/OpenSim.Services.LLLoginService/LLLoginService.cs` (629–654,
//!   964–1013, 1061–1094, 1096–1151, 1153–1162) with
//!   `SimulationServiceConnector.cs` (72–94, 96–107, 109–175, 300–443),
//!   `AgentCircuitData.cs` (131–150, 183–259), `EntityTransferContext.cs`
//!   (34–39, 63–80), `AvatarAppearance.cs` (201–295, 568–605, 634–688,
//!   781–869), `AvatarWearable.cs` (68, 119–165), `AvatarAttachment.cs`
//!   (58–66), `CapsUtil.cs` (53–57), `VersionInfo.cs` (76–79), `WebUtil.cs`
//!   (511–520, 584–743, 869–877) and `IAvatarService.cs` (274–460, read not
//!   copied): the avatar fetch, `LaunchAgentAtGrid`'s local branch and its
//!   fallback relaunches, the launch-failure path and the login marker in
//!   [`native`], and `MakeAgent`, `SetServiceURLs`, `LaunchAgentDirectly` and
//!   the connector's wire in [`launch`] (P1.13d, Q36d).
//!
//! Every reply class the row names is recorded from the pinned classes by
//! `cargo xtask login generate` into `fixtures/login` and compared here
//! byte for byte; the recordings, not a Ferroan round trip, are the
//! evidence, and so is the native service's: `tools/login-oracle`'s flow
//! mode — `cargo xtask login flow generate` and `flow verify` — constructs
//! the pin's real `LLLoginService` from a `[LoginService]`-shaped config with
//! seven `DispatchProxy` recorders over its protected fields and records, per
//! case under `fixtures/login/flow/`, the config, the request, the reply, the
//! stubs' configured inputs, the whole call sequence in order, every HTTP
//! exchange and the console transcript. `tests/login_flow.rs` feeds Ferroan
//! those same inputs through [`startup::open`] and [`native::LLLoginService`]
//! and compares its outputs against them; [`god_kill`]'s body is compared
//! against `flow/god-kill-request.xml`, the pin's own POST, and byte for byte
//! against `flow/god-kill.json`, the same POSTs as the writer emitted them —
//! the file that fixes the escaping, because a rendering read through a
//! document decodes a character reference back to the character it names.
//! Q36d moved the admission's boundary from the `Godlike` join at 628 to the
//! launch's answer at 654: [`native`]'s `admit_inner` now runs the pin's whole
//! `try` block — the avatar fetch, `LaunchAgentAtGrid`'s local branch, the
//! fallback relaunch loop, the launch-failure path and the login marker — so
//! every case the admission answers is compared against the recording's whole
//! call sequence and reply and not against a prefix. The one case whose reply
//! no static name carries — `godlike-flag`, whose launch fails at
//! `CreateAgent` — answers the general constructor at 649, is skipped by that
//! comparison and checked in `the_godlike_launch_matches_the_recording`, which
//! renders the pin's `ISimulationService` lines through the seam's stand-in
//! and reads the joined flags off the wire body. The destination decision no
//! `Login` reply carries is recorded on its own under
//! `fixtures/login/flow/destination.json` by driving the pin's private
//! `FindDestination` by reflection; `docs/found/Q36c.md` and
//! `docs/found/Q36d.md` name the boundary and the rest of what the recording
//! found.
//!
//! [`response`] holds the sections themselves: what `LLLoginResponse`'s main
//! constructor leaves in the reply object, in the order it fills them, and
//! [`response::build`] the reply `LLLoginService` constructs from them. The
//! sections are compared with `fixtures/login/reply-sections-*.xml` and
//! `fixtures/login/request-sections.json`, and the two key sets with
//! `fixtures/login/reply-keys-*.xml`, `fixtures/login/reply-keys-*.llsd` and
//! `fixtures/login/request-keys.json` — all three recorded from the pin's real
//! class by `cargo xtask login generate`, never from a Ferroan round trip.
//! [`keys::to_hashtable`] and [`keys::to_osd_map`] answer them,
//! [`buddy`] holds `ConvertFriendListItem` and the `BuddyList` the first of
//! them writes, and the member order stays folded on both sides because the
//! live `Hashtable` order is not fixed.
//!
//! [`open`] gates the section the way the pin's connector constructor does
//! and [`http`] dispatches the two serving modes of
//! `BaseHttpServer`'s login path. Until the native service is mounted over
//! the five Ferroan services, the
//! process refuses a grid that enables the connector: the pin's Robust
//! serves the three registrations around a null service when the module will
//! not load, and this build refuses the startup instead, so
//! `docs/found/Q36a.md` records the difference.

pub mod buddy;
pub mod failed;
pub mod god_kill;
pub mod handlers;
pub mod http;
pub mod keys;
pub mod launch;
pub mod native;
pub mod open;
pub mod response;
pub mod service;
pub mod startup;

pub use buddy::{BuddyInfo, BuddyList, convert_friend_list_item};
pub use failed::FailedLoginResponse;
pub use god_kill::{
    GOD_KILL_DIALOG, GOD_KILL_MESSAGE, GodKillSender, Outcome as GodKillOutcome, Session,
    god_kill_body, god_kill_fields, services_god_agent_id,
};
pub use handlers::{Appended, LLLoginHandlers};
pub use http::LoginHttp;
pub use keys::{HashValue, ReplyHash, array_list_to_osd_array, to_hashtable, to_osd_map};
pub use launch::{
    AgentCircuit, Attachment, CreateOutcome, LaunchAttempt, LaunchContext, LaunchError,
    LaunchMethod, LaunchQuery, LaunchReply, LaunchSender, QueryOutcome, ServiceUrls,
    WireAppearance, make_agent, random_circuit_code, set_service_urls, settle,
};
pub use native::{
    AccountRow, Admission, Admitted, AuthToken, CommandOutcome, Decision, Failure, GridUserInfoRow,
    LLLoginService, LoginStores, RegionRow, TELEPORT_GODLIKE, TELEPORT_VIA_HOME,
    TELEPORT_VIA_LOGIN, TELEPORT_VIA_REGION_ID, URI_REGEX,
};
pub use open::{CONNECTOR, DosOptions, LoginError, LoginSetup, PIN_MODULE, SECTION};
pub use response::{Reply, ReplyInputs, ReplySections, build, friends_list, welcome_message};
pub use service::{LoginFuture, LoginReply, LoginRequest, LoginService};
pub use startup::{ClientPattern, Startup};
