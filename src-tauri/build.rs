fn main() {
    // Some tests start a real server from scripts that live outside this repository; without them those tests are ignored.
    println!("cargo:rustc-check-cfg=cfg(server_fixtures)");
    if ["../../enterprise/test-support", "../../worker/test-support", "../../worker/demo-packs"].iter().all(|p| std::path::Path::new(p).is_dir()) {
        println!("cargo:rustc-cfg=server_fixtures");
    }
    // 微信语音是 SILK v3（Skype SDK，源码在 vendor/silk，BSD 式许可）：只用解码，自己声明三个函数，不用 bindgen（Windows 不必装 libclang）
    let files: Vec<_> = std::fs::read_dir("vendor/silk/src").unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "c")).collect();
    cc::Build::new().includes(["vendor/silk/src", "vendor/silk/interface"]).files(files).warnings(false).compile("silk");
    println!("cargo:rerun-if-changed=vendor/silk");
    // 不带窗口（关掉 gui，Docker 里的 `nuttle mcp`）：不跑 tauri_build
    if std::env::var_os("CARGO_FEATURE_GUI").is_none() {
        return;
    }
    // Windows：清单不让 tauri_build 嵌（它只嵌进应用），改由链接器给应用和测试程序都嵌同一份（见 windows-app.manifest 的说明）
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let m = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("windows-app.manifest");
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", m.display());
        println!("cargo:rerun-if-changed=windows-app.manifest");
        let attrs = tauri_build::Attributes::new().windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        tauri_build::try_build(attrs).expect("tauri_build");
        return;
    }
    tauri_build::build()
}
