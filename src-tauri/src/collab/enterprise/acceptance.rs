//! Opt-in integration harness. Uses production routes and trust, never the user's profile.
use std::{path::PathBuf, process::{Command, Stdio}, sync::Arc};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicit isolated licensed service and installed browser tooling"]
async fn standard_vendor_licensed_native_ui_three_roles() {
    let root = PathBuf::from(std::env::var_os("NUTTLE_ACCEPTANCE_SERVICE").expect("explicit isolated service directory required"));
    assert!(root.is_absolute() && root.join("service/enterprise.sqlite").is_file());
    let run = root.join(format!("native-{}", hex::encode(crate::carry::random::<8>())));
    crate::keyscope::install(&run);   // 同应用一样的凭据后端
    let mut tasks = Vec::new();
    let mut apps = Vec::new();
    let mut urls = Vec::new();
    for role in ["admin", "member", "guest"] {
        let path = run.join(role);
        let app = tokio::task::block_in_place(|| Arc::new(crate::store::open(path).unwrap()));
        tokio::task::block_in_place(|| crate::account::initialize_team_namespace(&app).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        urls.push(format!("http://{}", listener.local_addr().unwrap()));
        let router = crate::api::router(app.clone());
        tasks.push(tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); }));
        apps.push(app);
    }
    let native_fixture = if std::env::var("NUTTLE_ACCEPTANCE_SCENARIO").as_deref() == Ok("native-media") {
        let fixture = tokio::task::block_in_place(|| crate::wechat_local::prepare_acceptance_fixture(&run.join("admin"))).expect("owned native fixture initialization");
        for app in &apps { tasks.push(tokio::spawn(crate::team_sources::run(app.clone()))); }
        Some(fixture)
    } else { None };
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../enterprise/test-support/native-ui-acceptance.cjs");
    let result = tokio::task::block_in_place(|| {
        let mut command = Command::new("node");
        command.arg(script).env("NUTTLE_ACCEPTANCE_NATIVE", serde_json::to_string(&urls).unwrap())
            .env("NUTTLE_ACCEPTANCE_RUN", &run).stdin(Stdio::null()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
        if let Some(fixture) = &native_fixture { command.env("NUTTLE_ACCEPTANCE_WECHAT", fixture.to_string()); }
        #[cfg(windows)] { use std::os::windows::process::CommandExt; command.creation_flags(0x08000000); }
        command.status()
    });
    for task in tasks { task.abort(); }
    drop(apps);
    assert!(result.expect("browser acceptance process").success(), "see isolated results.json; profiles preserved at {}", run.display());
}
