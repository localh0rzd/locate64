//! The startup summary: one info line per resolved setting, each naming
//! where its value came from (ADR-0015).
use crate::test_log::LogCapture;

use locate64_server::{
    Seed, SeedDatabase, SeedRoot, Server, ServerOptions, SettingSource, StartError, Tls,
};
use std::path::Path;
use std::time::Duration;

fn vars(pairs: &[(&str, String)]) -> impl Fn(&str) -> Option<String> + use<> {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    move |k| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
}

/// Starts a Server on `options` and returns the lines it logged. A start that
/// fails after the summary (a missing certificate) still has its lines.
async fn summary(options: Result<ServerOptions, StartError>) -> Vec<String> {
    let log = LogCapture::install_debug();
    let started = tokio::time::timeout(Duration::from_secs(20), Server::start(options.unwrap()))
        .await
        .expect("start returned");
    if let Ok(server) = started {
        server.shutdown().await;
    }
    log.lines()
}

fn has(lines: &[String], text: &str) -> bool {
    lines.iter().any(|l| l == text)
}

fn loopback(state: &Path) -> Vec<(&'static str, String)> {
    vec![
        ("LOCATE64_DATA_DIR", state.display().to_string()),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_TLS", "off".into()),
    ]
}

#[tokio::test]
async fn the_data_directory_flag_is_named_as_the_source() {
    let state = tempfile::tempdir().unwrap();
    let env = vars(&loopback(Path::new("/not/used")));
    let lines = summary(ServerOptions::resolve_from(
        None,
        &env,
        Some((
            state.path().to_path_buf(),
            SettingSource::Flag("--data-dir".into()),
        )),
    ))
    .await;
    let want = format!(
        "Server data directory: {} (from --data-dir)",
        state.path().display()
    );
    assert!(has(&lines, &want), "{lines:?}");
}

#[tokio::test]
async fn the_data_directory_variable_and_the_default_are_named() {
    let state = tempfile::tempdir().unwrap();
    let env = vars(&loopback(state.path()));
    let lines = summary(ServerOptions::resolve(None, &env)).await;
    let want = format!(
        "Server data directory: {} (from LOCATE64_DATA_DIR)",
        state.path().display()
    );
    assert!(has(&lines, &want), "{lines:?}");

    // the default is a directory of the user's profile, so the test points
    // the resolved options elsewhere before starting
    let env = vars(&[
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_TLS", "off".into()),
    ]);
    let mut options = ServerOptions::resolve(None, &env).unwrap();
    options.data_dir = state.path().join("default-stand-in");
    let lines = summary(Ok(options)).await;
    let want = format!(
        "Server data directory: {} (default)",
        state.path().join("default-stand-in").display()
    );
    assert!(has(&lines, &want), "{lines:?}");
}

#[tokio::test]
async fn the_seed_file_is_named_or_none() {
    let state = tempfile::tempdir().unwrap();
    let env = vars(&loopback(state.path()));
    let lines = summary(ServerOptions::resolve(None, &env)).await;
    assert!(has(&lines, "Seed file: none"), "{lines:?}");
    let lines = summary(ServerOptions::resolve_from(
        Some((Path::new("/etc/locate64.toml"), "")),
        &env,
        None,
    ))
    .await;
    assert!(
        has(&lines, "Seed file: /etc/locate64.toml")
            || has(&lines, "Seed file: \\etc\\locate64.toml"),
        "{lines:?}"
    );
}

#[tokio::test]
async fn address_base_path_and_tls_name_the_seed_file_the_environment_or_the_default() {
    let state = tempfile::tempdir().unwrap();
    // all from the seed file
    let seed = "bind = \"127.0.0.1:0\"\nbase_path = \"/files\"\ntls = \"off\"\n";
    let env = vars(&[("LOCATE64_DATA_DIR", state.path().display().to_string())]);
    let lines = summary(ServerOptions::resolve(Some(seed), &env)).await;
    assert!(
        has(&lines, "Listening address: 127.0.0.1:0 (from seed file)"),
        "{lines:?}"
    );
    assert!(
        has(&lines, "Base path: /files (from seed file)"),
        "{lines:?}"
    );
    assert!(has(&lines, "TLS: off (from seed file)"), "{lines:?}");

    // the variables beat the file
    let env = vars(&[
        ("LOCATE64_DATA_DIR", state.path().display().to_string()),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_BASE_PATH", "/env".into()),
        ("LOCATE64_TLS", "off".into()),
    ]);
    let lines = summary(ServerOptions::resolve(Some(seed), &env)).await;
    assert!(
        has(
            &lines,
            "Listening address: 127.0.0.1:0 (from LOCATE64_BIND)"
        ),
        "{lines:?}"
    );
    assert!(
        has(&lines, "Base path: /env (from LOCATE64_BASE_PATH)"),
        "{lines:?}"
    );
    assert!(has(&lines, "TLS: off (from LOCATE64_TLS)"), "{lines:?}");

    // the defaults (bind and TLS stood in for, as they would listen on a fixed port)
    let env = vars(&[("LOCATE64_DATA_DIR", state.path().display().to_string())]);
    let mut options = ServerOptions::resolve(None, &env).unwrap();
    options.bind = "127.0.0.1:0".parse().unwrap();
    let lines = summary(Ok(options)).await;
    assert!(
        has(&lines, "Listening address: 127.0.0.1:0 (default)"),
        "{lines:?}"
    );
    assert!(has(&lines, "Base path: none (default)"), "{lines:?}");
    assert!(has(&lines, "TLS: self-signed (default)"), "{lines:?}");
}

#[tokio::test]
async fn tls_certificate_paths_name_their_sources() {
    let state = tempfile::tempdir().unwrap();
    let seed = "tls_cert = \"/seed/cert.pem\"\n";
    let env = vars(&[
        ("LOCATE64_DATA_DIR", state.path().display().to_string()),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_TLS_KEY", "/env/key.pem".into()),
    ]);
    // the files do not exist, so the start fails after the summary
    let lines = summary(ServerOptions::resolve(Some(seed), &env)).await;
    assert!(
        has(
            &lines,
            "TLS: certificate /seed/cert.pem (from seed file), key /env/key.pem (from LOCATE64_TLS_KEY)"
        ),
        "{lines:?}"
    );
}

#[tokio::test]
async fn databases_schedules_authentication_and_secrets() {
    let state = tempfile::tempdir().unwrap();
    let scan = state.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    let seed = format!(
        "bind = \"127.0.0.1:0\"\ntls = \"off\"\nguest_access = true\n\
         trusted_header = \"Remote-User\"\ntrusted_proxies = \"10.0.0.0/8, 192.168.1.5\"\n\
         oidc_issuer = \"http://127.0.0.1:9\"\noidc_allow_http = true\n\
         oidc_client_id = \"the-client\"\noidc_client_secret = \"file-secret-value\"\n\
         oidc_external_url = \"http://127.0.0.1:1\"\n\
         [databases.docs]\nschedule = \"every 6h\"\n\
         roots = [{{ scan_path = '{}', published_path = \"/docs\" }}]\n\
         [databases.plain]\nroots = [{{ scan_path = '{}', published_path = \"/plain\" }}]\n",
        scan.display(),
        scan.display()
    );
    let env = vars(&[
        (
            "LOCATE64_DATA_DIR",
            state.path().join("data").display().to_string(),
        ),
        ("LOCATE64_OIDC_CLIENT_SECRET", "env-secret-value".into()),
    ]);
    let lines = summary(ServerOptions::resolve(Some(&seed), &env)).await;
    let want = [
        format!(
            "Database docs: Scan path {}, Published path /docs",
            scan.display()
        ),
        "Authentication: OIDC issuer http://127.0.0.1:9, client id the-client, client secret: set, provider logout: on"
            .to_string(),
        "Authentication: trusted header remote-user".to_string(),
        "Authentication: trusted proxies 10.0.0.0/8, 192.168.1.5".to_string(),
        "Authentication: Guest access on".to_string(),
        "Update schedule for docs: every 6h".to_string(),
        "Update schedule for plain: none".to_string(),
    ];
    // in the order of the ticket: Databases, authentication, schedules
    let mut at = 0;
    for line in &want {
        let found = lines.iter().position(|l| l == line);
        let found = found.unwrap_or_else(|| panic!("missing `{line}` in {lines:?}"));
        assert!(found >= at, "`{line}` is out of order in {lines:?}");
        at = found;
    }
    let first = |prefix: &str| lines.iter().position(|l| l.starts_with(prefix)).unwrap();
    assert!(
        first("Server data directory") < first("Seed file"),
        "{lines:?}"
    );
    assert!(first("TLS: ") < first("Database docs"), "{lines:?}");
    assert!(
        first("Update schedule for plain") < first("ffmpeg: "),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains("secret-value")),
        "a secret was logged: {lines:?}"
    );

    // without a secret in either place
    let seed = seed.replace("oidc_client_secret = \"file-secret-value\"\n", "");
    let env = vars(&[(
        "LOCATE64_DATA_DIR",
        state.path().join("data").display().to_string(),
    )]);
    let lines = summary(ServerOptions::resolve(Some(&seed), &env)).await;
    assert!(
        has(
            &lines,
            "Authentication: OIDC issuer http://127.0.0.1:9, client id the-client, client secret: unset, provider logout: on"
        ),
        "{lines:?}"
    );
}

#[tokio::test]
async fn without_authentication_the_summary_says_so() {
    let state = tempfile::tempdir().unwrap();
    let env = vars(&loopback(state.path()));
    let lines = summary(ServerOptions::resolve(None, &env)).await;
    for line in [
        "Authentication: OIDC off",
        "Authentication: trusted header none",
        "Authentication: trusted proxies none",
        "Authentication: Guest access off",
    ] {
        assert!(has(&lines, line), "missing `{line}` in {lines:?}");
    }
}

#[tokio::test]
async fn the_content_tools_are_reported_in_one_wording() {
    let state = tempfile::tempdir().unwrap();
    let mut pairs = loopback(state.path());
    pairs.push(("LOCATE64_FFMPEG_PATH", "no-such-ffmpeg-locate64".into()));
    pairs.push(("LOCATE64_SVG_RENDERER_PATH", "no-such-svg-locate64".into()));
    let lines = summary(ServerOptions::resolve(None, &vars(&pairs))).await;
    assert!(
        lines.iter().any(|l| l.starts_with("ffmpeg: not found")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SVG renderer: not found")),
        "{lines:?}"
    );

    // the Server's own executable renders SVG, so that one is found
    let lines = summary(ServerOptions::resolve(None, &vars(&loopback(state.path())))).await;
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("SVG renderer: ") && !l.contains("not found")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_client_secret_from_the_seed_file_alone_is_set_and_never_printed() {
    let state = tempfile::tempdir().unwrap();
    let seed = "bind = \"127.0.0.1:0\"\ntls = \"off\"\n\
         oidc_issuer = \"http://127.0.0.1:9\"\noidc_allow_http = true\n\
         oidc_client_id = \"c\"\noidc_client_secret = \"only-in-the-file\"\n\
         oidc_external_url = \"http://127.0.0.1:1\"\n";
    let env = vars(&[("LOCATE64_DATA_DIR", state.path().display().to_string())]);
    let lines = summary(ServerOptions::resolve(Some(seed), &env)).await;
    assert!(
        has(
            &lines,
            "Authentication: OIDC issuer http://127.0.0.1:9, client id c, client secret: set, provider logout: on"
        ),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains("only-in-the-file")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn schedules_guest_access_and_databases_report_what_is_stored_not_only_the_seed() {
    let state = tempfile::tempdir().unwrap();
    let scan = state.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    let database = |schedule: Option<&str>| SeedDatabase {
        name: "docs".into(),
        roots: vec![SeedRoot {
            scan_path: scan.clone(),
            published_path: "/docs".into(),
            exclude: Vec::new(),
            global_exclude: true,
        }],
        schedule: schedule.map(str::to_string),
        ..SeedDatabase::default()
    };
    let options = |seed: Seed| ServerOptions {
        tls: Tls::Off,
        ..ServerOptions::new(state.path().join("data"), seed)
    };
    // the first start stores a schedule and Guest access
    let lines = summary(Ok(options(Seed {
        databases: vec![database(Some("every 6h"))],
        guest_access: Some(true),
        ..Seed::default()
    })))
    .await;
    assert!(
        has(&lines, "Update schedule for docs: every 6h"),
        "{lines:?}"
    );
    assert!(has(&lines, "Authentication: Guest access on"), "{lines:?}");
    // the second leaves both alone, so the stored ones are what is in force
    let lines = summary(Ok(options(Seed {
        databases: vec![database(None)],
        ..Seed::default()
    })))
    .await;
    assert!(
        has(&lines, "Update schedule for docs: every 6h"),
        "{lines:?}"
    );
    assert!(has(&lines, "Authentication: Guest access on"), "{lines:?}");
    let want = format!(
        "Database docs: Scan path {}, Published path /docs",
        scan.display()
    );
    assert!(has(&lines, &want), "{lines:?}");
}

#[tokio::test]
async fn with_debug_each_setting_is_logged_layer_by_layer() {
    let state = tempfile::tempdir().unwrap();
    let env = vars(&[
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_TLS", "off".into()),
        ("LOCATE64_ADMIN_PASSWORD", "sekrit-admin-pw".into()),
    ]);
    let file = Path::new("seed.toml");
    let lines = summary(ServerOptions::resolve_from(
        Some((file, "bind = \"0.0.0.0:26464\"\nmax_hits = 500\n")),
        &env,
        Some((
            state.path().to_path_buf(),
            SettingSource::Flag("--data-dir".into()),
        )),
    ))
    .await;
    let default_dir = locate64_core::default_data_dir().unwrap().join("server");
    for want in [
        "bind: default 127.0.0.1:26464, seed file 0.0.0.0:26464, LOCATE64_BIND 127.0.0.1:0 → 127.0.0.1:0".to_string(),
        "max_hits: default 1000000, seed file 500, LOCATE64_MAX_HITS unset → 500".to_string(),
        "max_stored_hits: default 2000000, seed file unset, LOCATE64_MAX_STORED_HITS unset → 2000000".to_string(),
        "admin_password: seed file unset, LOCATE64_ADMIN_PASSWORD set → set".to_string(),
        format!(
            "data_dir: default {}, seed file unset, LOCATE64_DATA_DIR unset, --data-dir {} → {}",
            default_dir.display(),
            state.path().display(),
            state.path().display()
        ),
    ] {
        assert!(has(&lines, &want), "missing `{want}` in {lines:#?}");
    }
    assert!(
        !lines.iter().any(|l| l.contains("sekrit-admin-pw")),
        "{lines:#?}"
    );
}

#[tokio::test]
async fn the_oidc_line_names_the_admin_group_when_one_is_set() {
    let state = tempfile::tempdir().unwrap();
    let seed = "bind = \"127.0.0.1:0\"\ntls = \"off\"\n\
         oidc_issuer = \"http://127.0.0.1:9\"\noidc_allow_http = true\n\
         oidc_client_id = \"c\"\noidc_admin_group = \"locate64-admins\"\n";
    let env = vars(&[("LOCATE64_DATA_DIR", state.path().display().to_string())]);
    let lines = summary(ServerOptions::resolve(Some(seed), &env)).await;
    assert!(
        has(
            &lines,
            "Authentication: OIDC issuer http://127.0.0.1:9, client id c, client secret: unset, provider logout: on, admin group: locate64-admins"
        ),
        "{lines:?}"
    );
}
