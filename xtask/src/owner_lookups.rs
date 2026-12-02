// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask live owner-lookups` proves the region's owner lookups against
//! the pinned Robust services: `getaccount`, Groups V2 `GETGROUP` (remote and
//! the same SQLite row), and `getuserforalias` on MySQL. Response bodies stay
//! in the scratch run. They are not republished.

#[cfg(not(target_os = "linux"))]
pub(crate) fn run() -> Result<String, String> {
    Err("the owner-lookups live comparison requires the Linux live build".into())
}

#[cfg(target_os = "linux")]
pub(crate) fn run() -> Result<String, String> {
    use std::thread;
    use std::time::Duration;

    let _state = crate::grid_state::claim()?;
    if !crate::live::grid_server_binary().is_file() {
        return Err("run cargo xtask live build first".to_string());
    }
    let run = crate::live::scratch_run().join(format!("owner-lookups-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&run).map_err(|error| error.to_string())?;
    accounts(&run)?;
    thread::sleep(Duration::from_secs(1));
    groups(&run)?;
    thread::sleep(Duration::from_secs(1));
    alias(&run)?;
    Ok(format!(
        "owner-lookups: account, group and alias match Pin9; replies in {}",
        run.display()
    ))
}

#[cfg(target_os = "linux")]
fn accounts(run: &std::path::Path) -> Result<(), String> {
    use std::fs;
    use uuid::Uuid;

    const KNOWN: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER_SCOPE: &str = "22222222-2222-4222-8222-222222222222";
    const UNKNOWN: &str = "33333333-3333-4333-8333-333333333333";

    let db = run.join("UserAccount.db");
    fs::copy(
        crate::repo_root().join("fixtures/db/sqlite/UserAccount.db"),
        &db,
    )
    .map_err(|error| format!("could not copy the account store: {error}"))?;
    let port = crate::ports::alloc_dynamic()?;
    let mut server = start_robust(run, "accounts", &account_ini(port, &db)?)?;
    crate::assets::wait_service(
        &mut server,
        "accounts",
        port,
        &run.join("accounts-robust.log"),
    )?;
    create_account(port, KNOWN)?;
    let capture = run.join("accounts.cap");
    let (front, proxies) = proxy(port, &capture)?;
    let front = front.port();
    let known = Uuid::parse_str(KNOWN).map_err(|error| error.to_string())?;
    let other = Uuid::parse_str(OTHER_SCOPE).map_err(|error| error.to_string())?;
    let unknown = Uuid::parse_str(UNKNOWN).map_err(|error| error.to_string())?;
    let uri = format!("http://127.0.0.1:{front}");
    proxies.block_on(async {
        let nil = Uuid::nil();
        if !ferroan_region::grid::user_exists(&uri, nil, known).await {
            return Err("nil-scope account was missing".to_string());
        }
        if !ferroan_region::grid::user_exists(&uri, other, known).await {
            return Err("other-scope account did not fall back to the zero scope".to_string());
        }
        if ferroan_region::grid::user_exists(&uri, nil, unknown).await {
            return Err("an unknown account was reported present".to_string());
        }
        if ferroan_region::grid::user_exists(&uri, nil, nil).await {
            return Err("the zero agent was reported present".to_string());
        }
        Ok(())
    })?;
    proxies.finish()?;
    drop(server);
    let rows = exchanges(&capture)?;
    if rows.len() != 3 {
        return Err(format!(
            "account lookups sent {} requests; the zero agent sends none",
            rows.len()
        ));
    }
    let forms = [
        account_form(Uuid::nil(), known),
        account_form(other, known),
        account_form(Uuid::nil(), unknown),
    ];
    for (index, form) in forms.iter().enumerate() {
        expect_request(&rows[index], "POST /accounts HTTP/", form)?;
    }
    expect_mapped(&rows[0].2, "result", Some(KNOWN))?;
    expect_mapped(&rows[1].2, "result", Some(KNOWN))?;
    expect_mapped(&rows[2].2, "result", None)?;
    fs::write(run.join("account-known.xml"), &rows[0].2).map_err(|error| error.to_string())?;
    fs::write(run.join("account-scope.xml"), &rows[1].2).map_err(|error| error.to_string())?;
    fs::write(run.join("account-missing.xml"), &rows[2].2).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn create_account(port: u16, known: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    let form = format!(
        "METHOD=createuser&FirstName=Owner&LastName=Lookup&Password=harness-password&Email=owner-lookup@example.com&PrincipalID={known}"
    );
    loop {
        let created = post_form(port, "/accounts", &form)?;
        let failed = created.body.windows(7).any(|window| window == b"Failure");
        let named = created
            .body
            .windows(known.len())
            .any(|window| window == known.as_bytes());
        if created.status == 200 && !failed && named {
            return Ok(());
        }
        if started.elapsed() > std::time::Duration::from_secs(30) {
            return Err("createuser did not return the account".to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(target_os = "linux")]
fn account_form(scope: uuid::Uuid, user: uuid::Uuid) -> String {
    format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getaccount&ScopeID={scope}&UserID={user}")
}

#[cfg(target_os = "linux")]
fn account_ini(port: u16, db: &std::path::Path) -> Result<String, String> {
    let db = db.to_str().ok_or("account database path is not utf-8")?;
    Ok(format!(
        "[Const]\nBaseHostname=127.0.0.1\nPrivatePort={port}\nPublicPort={port}\n\
         [Startup]\nRegistryLocation=.\nConsoleHistoryFileEnabled=false\n\
         EnableRobustSelfsignedCertSupport=false\n\
         [Network]\nport={port}\nbind_ip_address=127.0.0.1\n\
         [ServiceList]\nUserAccountServiceConnector={port}/OpenSim.Server.Handlers.dll:UserAccountServiceConnector\n\
         [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
         ConnectionString=\"Data Source={db};Version=3;\"\n\
         [UserAccountService]\n\
         LocalServiceModule=OpenSim.Services.UserAccountService.dll:UserAccountService\n\
         StorageProvider=OpenSim.Data.SQLite.dll\n\
         ConnectionString=\"Data Source={db};Version=3;\"\n\
         AllowCreateUser=true\nAllowSetAccount=true\n"
    ))
}

#[cfg(target_os = "linux")]
fn groups(run: &std::path::Path) -> Result<(), String> {
    use ferroan_config::Config;
    use ferroan_region::groups::GroupsClient;
    use std::fs;
    use std::process::Command;
    use uuid::Uuid;

    let fixture = crate::repo_root().join("fixtures");
    let db = run.join("groups.db");
    fs::copy(fixture.join("db/sqlite/os_groups_Store.db"), &db)
        .map_err(|error| error.to_string())?;
    let seed = fs::File::open(fixture.join("group-memberships/seed.sql"))
        .map_err(|error| error.to_string())?;
    if !Command::new("sqlite3")
        .arg("-bail")
        .arg(&db)
        .stdin(seed)
        .status()
        .map_err(|error| error.to_string())?
        .success()
    {
        return Err("could not seed the groups store".to_string());
    }
    let port = crate::ports::alloc_dynamic()?;
    let db_text = db.to_str().ok_or("groups database path is not utf-8")?;
    let ini = format!(
        "[Const]\nBaseHostname=127.0.0.1\nPrivatePort={port}\nPublicPort={port}\n\
         [Startup]\nRegistryLocation=.\nConsoleHistoryFileEnabled=false\n\
         EnableRobustSelfsignedCertSupport=false\n\
         [Network]\nport={port}\nbind_ip_address=127.0.0.1\n\
         [ServiceList]\nGroupsServiceConnector={port}/OpenSim.Addons.Groups.dll:GroupsServiceRobustConnector\n\
         [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
         ConnectionString=\"URI=file:{db_text}\"\n"
    );
    let mut server = start_robust(run, "groups", &ini)?;
    crate::assets::wait_service(&mut server, "groups", port, &run.join("groups-robust.log"))?;
    let east_form = format!(
        "GroupID={}&RequestingAgentID={}&METHOD=GETGROUP",
        Uuid::from_u128(10),
        Uuid::nil()
    );
    wait_direct(
        port,
        "/groups",
        &east_form,
        &Uuid::from_u128(10).to_string(),
    )?;
    let capture = run.join("groups.cap");
    let (front, proxies) = proxy(port, &capture)?;
    let remote = groups_remote(front.port())?;
    let local = groups_local(db_text)?;
    let east = Uuid::from_u128(10);
    let west = Uuid::from_u128(11);
    let missing = Uuid::from_u128(99);
    proxies.block_on(async {
        if !remote.group_exists(east).await {
            return Err("East has no group record".to_string());
        }
        if !remote.group_exists(west).await {
            return Err("West has no group record".to_string());
        }
        if remote.group_exists(missing).await {
            return Err("a missing group was reported present".to_string());
        }
        if remote.group_exists(Uuid::nil()).await {
            return Err("the zero group was reported present".to_string());
        }
        if !local.group_exists(east).await || !local.group_exists(west).await {
            return Err("the local groups connector missed a seeded row".to_string());
        }
        if local.group_exists(missing).await || local.group_exists(Uuid::nil()).await {
            return Err("the local groups connector reported a group that has no row".to_string());
        }
        if GroupsClient::from_config(&Config::parse("").map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?
            .group_exists(east)
            .await
        {
            return Err("a region with no groups module reported a group".to_string());
        }
        Ok(())
    })?;
    proxies.finish()?;
    drop(server);
    let rows = exchanges(&capture)?;
    if rows.len() != 3 {
        return Err(format!(
            "group lookups sent {} requests; the zero id sends none",
            rows.len()
        ));
    }
    for (index, id) in [east, west, missing].into_iter().enumerate() {
        expect_request(
            &rows[index],
            "POST /groups HTTP/",
            &format!(
                "GroupID={id}&RequestingAgentID={}&METHOD=GETGROUP",
                Uuid::nil()
            ),
        )?;
    }
    expect_mapped(&rows[0].2, "RESULT", Some(&east.to_string()))?;
    expect_mapped(&rows[1].2, "RESULT", Some(&west.to_string()))?;
    expect_mapped(&rows[2].2, "RESULT", None)?;
    fs::write(run.join("group-east.xml"), &rows[0].2).map_err(|error| error.to_string())?;
    fs::write(run.join("group-west.xml"), &rows[1].2).map_err(|error| error.to_string())?;
    fs::write(run.join("group-missing.xml"), &rows[2].2).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn groups_remote(port: u16) -> Result<ferroan_region::groups::GroupsClient, String> {
    let config = ferroan_config::Config::parse(&format!(
        "[Groups]\nEnabled=true\nModule=Groups Module V2\n\
         ServicesConnectorModule=Groups Remote Service Connector\n\
         GroupsServerURI=http://127.0.0.1:{port}/\n"
    ))
    .map_err(|error| error.to_string())?;
    ferroan_region::groups::GroupsClient::from_config(&config).map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn groups_local(db: &str) -> Result<ferroan_region::groups::GroupsClient, String> {
    let mut config = ferroan_config::Config::parse(
        "[Groups]\nEnabled=true\nModule=Groups Module V2\n\
         ServicesConnectorModule=Groups Local Service Connector\nRealm=os_groups\n",
    )
    .map_err(|error| error.to_string())?;
    config.set(
        "DatabaseService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set(
        "Groups",
        "ConnectionString",
        &format!("Data Source={db};Version=3"),
    );
    ferroan_region::groups::GroupsClient::from_config(&config).map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn alias(run: &std::path::Path) -> Result<(), String> {
    use std::fs;
    use uuid::Uuid;

    const ALIAS: &str = "44444444-4444-4444-8444-444444444444";
    const USER: &str = "55555555-5555-4555-8555-555555555555";
    const UNKNOWN: &str = "66666666-6666-4666-8666-666666666666";

    let mysql_port = crate::ports::alloc_dynamic()?;
    let mysql = start_mysql(mysql_port)?;
    apply_alias_schema(&mysql.name)?;
    insert_alias(&mysql.name, ALIAS, USER)?;
    let port = crate::ports::alloc_dynamic()?;
    let ini = alias_ini(port, mysql_port)?;
    let mut server = start_robust(run, "alias", &ini)?;
    crate::assets::wait_service(&mut server, "alias", port, &run.join("alias-robust.log"))?;
    let alias = Uuid::parse_str(ALIAS).map_err(|error| error.to_string())?;
    let user = Uuid::parse_str(USER).map_err(|error| error.to_string())?;
    let unknown = Uuid::parse_str(UNKNOWN).map_err(|error| error.to_string())?;
    let known_form = format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getuserforalias&AliasID={alias}");
    wait_direct(port, "/useralias", &known_form, USER)?;
    let capture = run.join("alias.cap");
    let (front, proxies) = proxy(port, &capture)?;
    let client = alias_client(front.port())?;
    proxies.block_on(async {
        if client.user_for_alias(alias).await != Some(user) {
            return Err("the known alias did not return its user".to_string());
        }
        if client.user_for_alias(unknown).await.is_some() {
            return Err("an unknown alias returned a user".to_string());
        }
        Ok(())
    })?;
    proxies.finish()?;
    drop(server);
    drop(mysql);
    let rows = exchanges(&capture)?;
    if rows.len() != 2 {
        return Err(format!("alias lookups sent {} requests", rows.len()));
    }
    let unknown_form =
        format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getuserforalias&AliasID={unknown}");
    expect_request(&rows[0], "POST /useralias HTTP/", &known_form)?;
    expect_request(&rows[1], "POST /useralias HTTP/", &unknown_form)?;
    expect_mapped(&rows[0].2, "result", Some(USER))?;
    expect_mapped(&rows[1].2, "result", None)?;
    fs::write(run.join("alias-known.xml"), &rows[0].2).map_err(|error| error.to_string())?;
    fs::write(run.join("alias-missing.xml"), &rows[1].2).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn wait_direct(port: u16, path: &str, form: &str, id: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    loop {
        let reply = post_form(port, path, form)?;
        if reply.status == 200
            && reply
                .body
                .windows(id.len())
                .any(|window| window == id.as_bytes())
        {
            return Ok(());
        }
        if started.elapsed() > std::time::Duration::from_secs(30) {
            return Err(format!("{path} did not become ready"));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(target_os = "linux")]
fn alias_client(port: u16) -> Result<ferroan_region::alias::AliasClient, String> {
    let config = ferroan_config::Config::parse(&format!(
        "[Modules]\nUserAliasServices=RemoteUserAliasServicesConnector\n\
         [UserAliasService]\nUserAliasServerURI=http://127.0.0.1:{port}/\n"
    ))
    .map_err(|error| error.to_string())?;
    ferroan_region::alias::AliasClient::from_config(&config).map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn alias_ini(port: u16, mysql: u16) -> Result<String, String> {
    // The password stays in the ini file the process reads. It is not logged.
    let connection = format!(
        "Server=127.0.0.1;Port={mysql};Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false"
    );
    Ok(format!(
        "[Const]\nBaseHostname=127.0.0.1\nPrivatePort={port}\nPublicPort={port}\n\
         [Startup]\nRegistryLocation=.\nConsoleHistoryFileEnabled=false\n\
         EnableRobustSelfsignedCertSupport=false\n\
         [Network]\nport={port}\nbind_ip_address=127.0.0.1\n\
         [ServiceList]\nUserAliasServiceConnector={port}/OpenSim.Server.Handlers.dll:UserAliasServiceConnector\n\
         [DatabaseService]\nStorageProvider=OpenSim.Data.MySQL.dll:MySQLUserAliasData\n\
         ConnectionString=\"{connection}\"\n\
         [UserAliasService]\n\
         LocalServiceModule=OpenSim.Services.UserAccountService.dll:UserAliasService\n\
         StorageProvider=OpenSim.Data.MySQL.dll:MySQLUserAliasData\n\
         ConnectionString=\"{connection}\"\n\
         Realm=UserAlias\n"
    ))
}

#[cfg(target_os = "linux")]
struct Mysql {
    name: String,
}

#[cfg(target_os = "linux")]
impl Drop for Mysql {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(target_os = "linux")]
fn start_mysql(port: u16) -> Result<Mysql, String> {
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::Duration;

    let name = format!("ferroan-q377-alias-{}", std::process::id());
    let _ = Command::new("docker")
        .args(["rm", "-f", &name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!("owner-lookups: starting the alias store");
    let status = Command::new("docker")
        .args([
            "run",
            "-d",
            "--name",
            &name,
            "-e",
            "MYSQL_ROOT_PASSWORD=ferroan",
            "-e",
            "MYSQL_DATABASE=ferroan",
            "-e",
            "MYSQL_USER=ferroan",
            "-e",
            "MYSQL_PASSWORD=ferroan",
            "-p",
            &format!("127.0.0.1:{port}:3306"),
            "mysql:8.4",
            "--character-set-server=utf8mb3",
            "--collation-server=utf8mb3_general_ci",
        ])
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("could not run docker: {error}"))?;
    if !status.success() {
        let _ = Command::new("docker")
            .args(["rm", "-f", &name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Err(format!("docker run exited with {status}"));
    }
    let mysql = Mysql { name: name.clone() };
    for _ in 0..60 {
        let ready = Command::new("docker")
            .args([
                "exec",
                &name,
                "mysqladmin",
                "ping",
                "--protocol=TCP",
                "-h127.0.0.1",
                "-uroot",
                "-pferroan",
                "--silent",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if matches!(ready, Ok(status) if status.success()) {
            return Ok(mysql);
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err("the alias store did not become ready".into())
}

#[cfg(target_os = "linux")]
fn apply_alias_schema(name: &str) -> Result<(), String> {
    let path = crate::http_oracle::reference_root()?
        .join("OpenSim-Tranquillity/Source/OpenSim.Data.MySQL/Resources/UserAlias.migrations");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read the alias migration: {error}"))?;
    let sql: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with(':'))
        .collect::<Vec<_>>()
        .join("\n");
    mysql_sql(name, &sql)
}

#[cfg(target_os = "linux")]
fn insert_alias(name: &str, alias: &str, user: &str) -> Result<(), String> {
    mysql_sql(
        name,
        &format!(
            "INSERT INTO UserAlias (AliasID, UserID, Description) VALUES ('{alias}', '{user}', 'owner');\n"
        ),
    )
}

#[cfg(target_os = "linux")]
fn mysql_sql(name: &str, sql: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new("docker")
        .args([
            "exec",
            "-i",
            name,
            "mysql",
            "-uroot",
            "-pferroan",
            "ferroan",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not run mysql: {error}"))?;
    child
        .stdin
        .take()
        .ok_or("mysql stdin is closed")?
        .write_all(sql.as_bytes())
        .map_err(|error| format!("could not write the alias statement: {error}"))?;
    let output = child
        .wait_with_output()
        .map_err(|error| format!("could not finish mysql: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "the alias statement failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(target_os = "linux")]
fn start_robust(
    run: &std::path::Path,
    name: &str,
    ini: &str,
) -> Result<crate::assets::Owned, String> {
    use std::fs;
    let bin = crate::live::grid_server_binary();
    let empty = run.join(format!("{name}-empty"));
    fs::create_dir_all(&empty).map_err(|error| error.to_string())?;
    let ini_path = run.join(format!("{name}.ini"));
    crate::live::write_secret(&ini_path, ini)?;
    crate::assets::spawn_owned(
        &bin,
        &[
            "--inimaster",
            ini_path.to_str().ok_or("invalid ini path")?,
            "--inidirectory",
            empty.to_str().ok_or("invalid config path")?,
            "--console",
            "basic",
        ],
        bin.parent().ok_or("missing live build")?,
        &run.join(format!("{name}-robust.log")),
        true,
        true,
    )
}

#[cfg(target_os = "linux")]
fn proxy(
    upstream: u16,
    capture: &std::path::Path,
) -> Result<(std::net::SocketAddr, crate::live_proxy::Proxies), String> {
    use std::net::{Ipv4Addr, SocketAddr};

    let front = crate::ports::alloc_dynamic()?;
    let address = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let (fronts, proxies) = crate::live_proxy::Proxies::start(&[(
        address(front),
        address(upstream),
        capture.to_path_buf(),
    )])?;
    let front = *fronts.first().ok_or("missing owner-lookups proxy")?;
    Ok((front, proxies))
}

#[cfg(target_os = "linux")]
struct Reply {
    status: u16,
    body: Vec<u8>,
}

#[cfg(target_os = "linux")]
fn post_form(port: u16, path: &str, body: &str) -> Result<Reply, String> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    use std::time::Duration;

    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let started = std::time::Instant::now();
    loop {
        match TcpStream::connect_timeout(&address, Duration::from_secs(2)) {
            Ok(mut stream) => {
                stream
                    .set_nodelay(true)
                    .map_err(|error| format!("could not set TCP_NODELAY: {error}"))?;
                stream
                    .set_read_timeout(Some(Duration::from_secs(20)))
                    .map_err(|error| error.to_string())?;
                let request = format!(
                    "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
                     Content-Type: application/x-www-form-urlencoded\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .write_all(request.as_bytes())
                    .map_err(|error| format!("could not write the service request: {error}"))?;
                let mut bytes = Vec::new();
                stream
                    .read_to_end(&mut bytes)
                    .map_err(|error| format!("could not read the service response: {error}"))?;
                return parse_reply(&bytes);
            }
            Err(error) if started.elapsed() > Duration::from_secs(30) => {
                return Err(format!("could not connect to 127.0.0.1:{port}: {error}"));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[cfg(target_os = "linux")]
fn parse_reply(bytes: &[u8]) -> Result<Reply, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "service reply is not utf-8")?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("service reply has no body")?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .ok_or("service reply has no status")?;
    Ok(Reply {
        status,
        body: body.as_bytes().to_vec(),
    })
}

#[cfg(target_os = "linux")]
fn exchanges(capture: &std::path::Path) -> Result<Vec<(String, String, Vec<u8>)>, String> {
    use ferroan_capture::Kind;

    let records = crate::grid::ferrobot_capture::http_records(&[capture.to_path_buf()])?;
    if records.len() % 2 != 0 {
        return Err("an owner-lookups exchange is incomplete".to_string());
    }
    let mut rows = Vec::new();
    for pair in records.chunks(2) {
        if pair[0].kind != Kind::HttpRequest || pair[1].kind != Kind::HttpResponse {
            return Err("unexpected owner-lookups capture record".to_string());
        }
        let line = request_line(&pair[0].bytes)?;
        let request = http_body(&pair[0].bytes)?;
        let response = http_body(&pair[1].bytes)?;
        rows.push((
            line,
            std::str::from_utf8(request)
                .map_err(|_| "owner-lookups request is not utf-8")?
                .to_owned(),
            response.to_vec(),
        ));
    }
    Ok(rows)
}

#[cfg(target_os = "linux")]
fn request_line(bytes: &[u8]) -> Result<String, String> {
    let end = bytes
        .windows(2)
        .position(|window| window == b"\r\n")
        .ok_or("owner-lookups request has no request line")?;
    std::str::from_utf8(&bytes[..end])
        .map_err(|_| "owner-lookups request line is not utf-8".to_string())
        .map(str::to_owned)
}

#[cfg(target_os = "linux")]
fn http_body(bytes: &[u8]) -> Result<&[u8], String> {
    bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| &bytes[index + 4..])
        .ok_or_else(|| "missing HTTP headers".to_string())
}

#[cfg(target_os = "linux")]
fn expect_request(row: &(String, String, Vec<u8>), path: &str, form: &str) -> Result<(), String> {
    if !row.0.starts_with(path) || row.1 != form {
        return Err(format!("owner-lookups request was not {path}"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn expect_mapped(body: &[u8], key: &str, id: Option<&str>) -> Result<(), String> {
    use ferroan_http::Field;

    let text = std::str::from_utf8(body).map_err(|_| "owner-lookups reply is not utf-8")?;
    let reply = ferroan_http::parse_xml_response(text).map_err(|error| error.to_string())?;
    match (reply.get(key), id) {
        (Some(Field::Map(map)), Some(id)) => {
            let present = map.values().any(|value| match value {
                Field::Str(text) => text == id,
                _ => false,
            }) || text.contains(id);
            if present && text.contains(id) {
                Ok(())
            } else {
                Err("owner-lookups reply did not name the id".into())
            }
        }
        (Some(Field::Map(_)), None) => Err("owner-lookups reply was a record".into()),
        (Some(_), None) => {
            if text.to_ascii_lowercase().contains("null") {
                Ok(())
            } else {
                Err("owner-lookups miss was not null".into())
            }
        }
        _ => Err("owner-lookups reply had no result".into()),
    }
}
