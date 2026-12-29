use std::path::PathBuf;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));

    // Pre-flight Ruling #7 (1): Ensure `../dist/index.html` exists so `tauri::generate_context!()`
    // compiles cleanly during `cargo test --workspace` before the Vite frontend is built,
    // without ever overwriting a real Vite build when `../dist/index.html` already exists.
    let dist_dir = manifest_dir.join("../dist");
    let dist_index = dist_dir.join("index.html");
    if !dist_index.exists() {
        std::fs::create_dir_all(&dist_dir).expect("failed to create placeholder ../dist directory");
        std::fs::write(
            &dist_index,
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>OutWriter</title></head><body><div id=\"root\"></div></body></html>\n",
        )
        .expect("failed to write placeholder ../dist/index.html");
    }

    // Pre-flight Ruling #7 (2): Ensure `binaries/outwriter-<TARGET>[.exe]` exists as a build stub
    // when absent so `bundle.externalBin` validation succeeds during `cargo test --workspace`.
    if let Ok(target) = std::env::var("TARGET")
        && !target.trim().is_empty()
    {
        let bin_dir = manifest_dir.join("binaries");
        let ext = if target.contains("windows") {
            ".exe"
        } else {
            ""
        };
        let sidecar_path = bin_dir.join(format!("outwriter-{target}{ext}"));
        if !sidecar_path.exists() {
            std::fs::create_dir_all(&bin_dir)
                .expect("failed to create apps/desktop/src-tauri/binaries directory");
            std::fs::write(&sidecar_path, b"")
                .expect("failed to write placeholder outwriter sidecar stub");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &sidecar_path,
                    std::fs::Permissions::from_mode(0o755),
                );
            }
        }
    }

    tauri_build::build();
}
