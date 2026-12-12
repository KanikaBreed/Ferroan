// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The grid-services process. This build listens for the asset, user-account,
//! user-alias, authentication, authorization, avatar, agent-preferences,
//! estate, Experience, friends, inventory, grid and mute-list routes whose ini
//! sections are present. It also serves the configured XBakes connector on
//! this listener. When the appearance connector is selected, the viewer bake
//! read is served on the connector's public port. A port of 0, or
//! `[Network] port`, shares this listener. Any other port is its own
//! listener, and `GET /texture` is not mounted here.
//!
//! The login connector gates the same way — listed in `[ServiceList]` or
//! `[Startup] ServiceConnectors`, or, with no list, when `[LoginService]` is
//! present — and the process refuses it: the native login service is the
//! next part of the row (P1.13b), and the pin's Robust survives a connector
//! whose module will not load where this build refuses the startup, a
//! difference `docs/found/Q36a.md` records.
//!
//! Configuration is loaded the way `GridServerConfigSource` loads it.
//! `--inimaster` defaults to `OpenSim.Server.GridServer.ini` in the working
//! directory. Repeat `--inifile` for extra files. `--inidirectory` defaults
//! to `config` and is skipped when that directory is absent.
//!
//! An asset database must already be a Tranquillity AssetStore: SQLite version
//! 6, MySQL version 10, or PostgreSQL version 9. A user-account database must
//! already be at UserAccount version 4. An authentication database must
//! already be an AuthStore: SQLite version 2, MySQL version 4, or PostgreSQL
//! version 3. A grid-user database must already be a GridUserStore: SQLite
//! version 1, MySQL version 2, or PostgreSQL version 2. An agent preferences
//! database must already be AgentPrefs: SQLite version 2, MySQL version 1, or
//! PostgreSQL version 1. A friends database must already be a FriendsStore:
//! SQLite version 2, MySQL version 4, or PostgreSQL version 3. A mute-list
//! database must already be a MuteListStore: SQLite version 1, MySQL version 1,
//! or PostgreSQL version 2. An inventory database must already be a
//! XInventoryStore: SQLite version 3, the only backend the inventory service
//! reads have. This program does not create or migrate those
//! files. User aliases need a table the pin does not ship for SQLite; the
//! process refuses to start that section until the table exists.
//! Authorization does not open a database. The estate, Experience and
//! inventory connectors are served only when listed in `[ServiceList]` or
//! `[Startup] ServiceConnectors` (or, with no list, when their section is
//! present). The shipped grid ini comments the first two out and lists the
//! inventory one on the port `[Network]` itself uses, so it serves
//! `POST /xinventory`; an ini that drops that line does not, and an ini with no
//! list at all serves all three from their sections. An estate database must
//! already be an EstateStore: SQLite version 13, MySQL version 38, or
//! PostgreSQL version 16. An Experience database must be MySQL Experience
//! version 4, the only Experience store the pin has. A grid service regions
//! database must already be a Tranquillity regions store, and the pin has
//! three: Null, MySQL version 11 and PostgreSQL, with no SQLite one. This
//! build's grid opener serves the Null and MySQL ones and refuses a
//! `StorageProvider` naming the PostgreSQL regions store the services crate
//! already ships, which the pin's `GridServiceBase` loads like any other
//! `IRegionData` plugin, so the start refuses and the process exits with it.
//! The Groups V2 connector serves `POST /groups` and is selected the way the
//! estate and Experience connectors are; it opens a SQLite `os_groups_Store`
//! (version 2) and the grid-user store its `[GridUserService]` section names.
//! Its write methods are P1.10e and answer an unknown method until then.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::env;
use std::process::ExitCode;

use axum::Router;
use ferroan_config::GridLoad;
use ferroan_services::bakes::Bakes;
use ferroan_services::{
    AccountHttp, AgentPreferencesHttp, AliasHttp, AppearanceHttp, AssetHttp, AuthHttp, AvatarHttp,
    EstateHttp, ExperienceHttp, FriendsHttp, GridHttp, GridUserHttp, GroupsHttp, InventoryHttp,
    LoginSetup, MuteListHttp, PresenceHttp, authorization_router, listen_address, network_port,
    open_authorization,
};

mod status;
use tokio::net::TcpListener;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ferroan-robust: {error}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    let load = arguments()?;
    let resolved = load.load().map_err(|error| error.to_string())?;
    let settings =
        ferroan_log::Settings::from_config("ferroan-robust", &resolved.config, None, None)
            .map_err(|error| error.to_string())?;
    let log_guard = ferroan_log::install(&settings).map_err(|error| error.to_string())?;
    for warning in &resolved.warnings {
        let missing = &warning.value;
        tracing::warn!("ferroan-robust: include not found: {missing}");
    }
    let port = network_port(&resolved.config).map_err(|error| error.to_string())?;
    let listen = listen_address(&resolved.config).map_err(|error| error.to_string())?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async move {
        let config = &resolved.config;
        let assets = config.section_names().any(|name| name == "AssetService");
        let accounts = config
            .section_names()
            .any(|name| name == "UserAccountService");
        let aliases = config
            .section_names()
            .any(|name| name == "UserAliasService");
        let auth = config
            .section_names()
            .any(|name| name == "AuthenticationService");
        let authorization = config
            .section_names()
            .any(|name| name == "AuthorizationService");
        let avatars = config.section_names().any(|name| name == "AvatarService");
        let bakes = Bakes::configured(config, port).map_err(|e| e.to_string())?;
        let griduser = config.section_names().any(|name| name == "GridUserService");
        let grid = config.section_names().any(|name| name == "GridService");
        let presence = config.section_names().any(|name| name == "PresenceService");
        let appearance = AppearanceHttp::selected(config, port).map_err(|error| error.to_string())?;
        if appearance.is_some() && (!avatars || !assets) {
            return Err(
                "AppearanceService requires AvatarService and AssetService".to_string(),
            );
        }
        let agentprefs = config
            .section_names()
            .any(|name| name == "AgentPreferencesService");
        let friends = config
            .section_names()
            .any(|name| name == "FriendsService");
        let inventory =
            InventoryHttp::selected(config, port).map_err(|error| error.to_string())?;
        let mutelist = config
            .section_names()
            .any(|name| name == "MuteListService");
        let estates = EstateHttp::selected(config, port).map_err(|error| error.to_string())?;
        let experiences =
            ExperienceHttp::selected(config, port).map_err(|error| error.to_string())?;
        let groups = GroupsHttp::selected(config, port).map_err(|error| error.to_string())?;
        let login = LoginSetup::selected(config, port).map_err(|error| error.to_string())?;
        if !presence
            && !assets
            && !accounts
            && !aliases
            && !auth
            && !authorization
            && !griduser
            && !grid
            && !avatars
            && !agentprefs
            && !friends
            && !inventory
            && !mutelist
            && !estates
            && !experiences
            && !groups
            && !login
            && bakes.is_none()
            && appearance.is_none()
        {
            return Err(
                "no AssetService, UserAccountService, UserAliasService, AuthenticationService, AuthorizationService, AvatarService, AppearanceService, BakedTextureService, PresenceService, AgentPreferencesService, EstateDataRobustConnector, ExperienceServiceConnector, GroupsServiceRobustConnector, GridUserService, GridService, FriendsService, InventoryService, MuteListService or LoginService section"
                    .to_string(),
            );
        }
        if login {
            // The native login service is the next part of the row
            // (P1.13b, Q36b): open() validates every read the pin's
            // connector makes, and this build refuses the module because it
            // has no login service to serve yet. Q36b replaces the refusal
            // with the open-and-merge the estate lane uses.
            let setup = LoginSetup::open(config).map_err(|error| error.to_string())?;
            return Err(setup.refusal());
        }
        let mut router = Router::new();
        let mut pools = status::Pools::default();
        let mut opened_assets = None;
        let mut opened_avatars = None;
        if assets {
            let http = AssetHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.asset(http.clone());
            opened_assets = Some(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: asset service on {listen}:{port}");
        }
        if accounts {
            let http = AccountHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.account(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: user account service on {listen}:{port}");
        }
        if aliases {
            let http = AliasHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.alias(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: user alias service on {listen}:{port}");
        }
        if auth {
            let http = AuthHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.auth(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: authentication service on {listen}:{port}");
        }
        if authorization {
            open_authorization(config).map_err(|error| error.to_string())?;
            router = router.merge(authorization_router());
            tracing::info!("ferroan-robust: authorization service on {listen}:{port}");
        }
        if avatars {
            let http = AvatarHttp::open(config).await.map_err(|error| error.to_string())?;
            pools = pools.avatar(http.clone());
            opened_avatars = Some(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: avatar service on {listen}:{port}");
        }
        // `public_port` is set only when the connector names a port other than
        // 0 and other than `[Network] port` (`MainServer.GetHttpServer`).
        // That listener alone serves `GET /texture`. The appearance tests bind
        // both ports and fetch the bake on the advertised one.
        let mut texture_serve = None;
        if let Some(route) = appearance {
            let avatars = opened_avatars.ok_or("AppearanceService requires AvatarService")?;
            let assets = opened_assets.ok_or("AppearanceService requires AssetService")?;
            let http = AppearanceHttp::open(config, &route.section, &avatars, assets)
                .await
                .map_err(|error| error.to_string())?;
            let bake_port = match route.public_port {
                Some(public_port) => {
                    texture_serve = Some((public_port, http.into_router()));
                    public_port
                }
                None => {
                    router = router.merge(http.into_router());
                    port
                }
            };
            tracing::info!("ferroan-robust: viewer bake read on {listen}:{bake_port}");
        }
        if let Some(cache) = bakes {
            router = router.merge(cache.clone().into_router());
            log_guard.register_console_command(&["delete", "bakes"], Bakes::DELETE_HELP,
                move |args| cache.delete(args).to_owned());
            tracing::info!("ferroan-robust: baked-texture cache on {listen}:{port}");
        }
        if presence {
            let http = PresenceHttp::open(config).await.map_err(|error| error.to_string())?;
            pools = pools.presence(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: presence service on {listen}:{port}");
        }
        if griduser {
            let http = GridUserHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.griduser(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: grid user service on {listen}:{port}");
        }
        if grid {
            let http = GridHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.grid(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: grid service on {listen}:{port}");
        }
        if agentprefs {
            let http = AgentPreferencesHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.agentprefs(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: agent preferences service on {listen}:{port}");
        }
        if friends {
            let http =
                FriendsHttp::open(config).await.map_err(|error| error.to_string())?;
            pools = pools.friends(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: friends service on {listen}:{port}");
        }
        if inventory {
            let http = InventoryHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.inventory(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: inventory service on {listen}:{port}");
        }
        if mutelist {
            let http = MuteListHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.mutelist(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: mute list service on {listen}:{port}");
        }
        if estates {
            let http = EstateHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.estate(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: estate service on {listen}:{port}");
        }
        if experiences {
            let http = ExperienceHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.experience(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: experience service on {listen}:{port}");
        }
        if groups {
            let http = GroupsHttp::open(config)
                .await
                .map_err(|error| error.to_string())?;
            pools = pools.groups(http.clone());
            router = router.merge(http.into_router());
            tracing::info!("ferroan-robust: groups service on {listen}:{port}");
        }
        if let Some(console) = log_guard.console_router() {
            router = router.merge(console);
        }
        router = router.merge(status::status_router(config));
        let meters = std::sync::Arc::new(status::RobustMeters::new(pools));
        ferroan_diag::set_context("ferroan-robust", "");
        ferroan_diag::set_configuration(&format!("server=ferroan-robust listen={listen}:{port}"));
        ferroan_diag::set_snapshot({
            let meters = std::sync::Arc::clone(&meters);
            std::sync::Arc::new(move || meters.diag_lines())
        });
        router = status::with_request_counts(router, meters.clone());
        let metrics = status::metrics_listen(config)?;
        let listener = TcpListener::bind((listen, port))
            .await
            .map_err(|error| error.to_string())?;
        let texture_job = match texture_serve {
            Some((public_port, texture_router)) => {
                let texture_listener = TcpListener::bind((listen, public_port))
                    .await
                    .map_err(|error| error.to_string())?;
                Some(axum_serve(texture_listener, texture_router))
            }
            None => None,
        };
        let metrics_job = match metrics {
            Some(address) => {
                let metrics_listener = TcpListener::bind(address)
                    .await
                    .map_err(|error| error.to_string())?;
                Some(axum_serve(metrics_listener, status::metrics_router(meters)))
            }
            None => None,
        };
        let service = axum_serve(listener, router);
        match (metrics_job, texture_job) {
            (Some(scrape), Some(texture)) => tokio::try_join!(service, scrape, texture).map(|_| ()),
            (Some(scrape), None) => tokio::try_join!(service, scrape).map(|_| ()),
            (None, Some(texture)) => tokio::try_join!(service, texture).map(|_| ()),
            (None, None) => service.await,
        }
    })
}

async fn axum_serve(listener: TcpListener, router: axum::Router) -> Result<(), String> {
    axum::serve(ferroan_http::accepted_nodelay(listener), router)
        .await
        .map_err(|error| error.to_string())
}

fn arguments() -> Result<GridLoad, String> {
    let mut ini_master = None;
    let mut ini_files = Vec::new();
    let mut ini_directory = Some("config".to_string());
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!(
                    "usage: ferroan-robust [--inimaster FILE] [--inifile FILE] [--inidirectory DIR]"
                );
                std::process::exit(0);
            }
            "--inimaster" => ini_master = Some(next_value(&mut args, "--inimaster")?),
            "--inifile" => ini_files.push(next_value(&mut args, "--inifile")?),
            "--inidirectory" => {
                ini_directory = Some(next_value(&mut args, "--inidirectory")?);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(GridLoad {
        config_dir: env::current_dir().map_err(|error| error.to_string())?,
        ini_master,
        ini_files,
        ini_directory,
        environment: env::vars().collect(),
    })
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .filter(|value| !value.starts_with("--"))
        .ok_or_else(|| format!("{flag} needs a value"))
}
