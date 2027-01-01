/// 版は core/Cargo.toml の1か所で決める。ここで読んで、exe の情報(ファイルの版)と Tauri へ渡す
fn main() {
    let toml = "../core/Cargo.toml";
    println!("cargo:rerun-if-changed={toml}");
    let text = std::fs::read_to_string(toml).expect("core/Cargo.toml が読めません");
    let version = text
        .lines()
        .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        .expect("core/Cargo.toml に version がありません");
    let config = format!("{{\"version\":\"{version}\"}}");
    std::env::set_var("TAURI_CONFIG", &config); // tauri_build が読む
    println!("cargo:rustc-env=TAURI_CONFIG={config}"); // generate_context! が読む
    tauri_build::build()
}
