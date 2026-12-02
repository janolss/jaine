fn main() {
    // `bundle.resources` makes Tauri require `dist/jaine` (the agent distribution) at build
    // time. Checks, tests and `tauri dev` do not need the real one, so debug builds get an
    // empty folder if it is missing. Release builds (the installers) never do: they must
    // have the distribution that `scripts/build.sh|build.ps1` builds.
    if std::env::var("PROFILE").is_ok_and(|profile| profile == "debug") {
        let _ = std::fs::create_dir_all("../dist/jaine");
    }
    tauri_build::build()
}
