// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The login wire layer: `LLLoginServiceInConnector`'s registrations,
//! `LLLoginHandlers`' three handlers, and `LLFailedLoginResponse`'s eight
//! failed replies (P1.13a, Q36a).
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
//!
//! Every reply class the row names is recorded from the pinned classes by
//! `cargo xtask login generate` into `fixtures/login` and compared here
//! byte for byte; the recordings, not a Ferroan round trip, are the
//! evidence. The native login service — `LLLoginService`'s admission and
//! reply ports — is the next part of the row (P1.13b, Q36b); [`service`]
//! holds the seam it will plug into.
//!
//! [`open`] gates the section the way the pin's connector constructor does
//! and [`http`] dispatches the two serving modes of
//! `BaseHttpServer`'s login path. Until the native service lands, the
//! process refuses a grid that enables the connector: the pin's Robust
//! serves the three registrations around a null service when the module will
//! not load, and this build refuses the startup instead, so
//! `docs/found/Q36a.md` records the difference.

pub mod failed;
pub mod handlers;
pub mod http;
pub mod open;
pub mod service;

pub use failed::FailedLoginResponse;
pub use handlers::{Appended, LLLoginHandlers};
pub use http::LoginHttp;
pub use open::{CONNECTOR, DosOptions, LoginError, LoginSetup, PIN_MODULE, SECTION};
pub use service::{LoginReply, LoginRequest, LoginService};
