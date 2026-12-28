use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Version of the launcher being installed: `MINO_VERSION` env var (set by CI)
/// or the `version` field of the launcher's Cargo.toml.
fn find_version(root: &Path) -> String {
    if let Ok(v) = std::env::var("MINO_VERSION") {
        let v = v.trim().trim_start_matches(['v', 'V']).to_string();
        if !v.is_empty() {
            return v;
        }
    }
    let cargo = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    for line in cargo.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("version") {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let v = rest.trim().trim_matches('"').to_string();
                if !v.is_empty() {
                    return v;
                }
            }
        }
    }
    "1.0.0".to_string()
}

fn main() {
    println!("cargo:rerun-if-env-changed=MINO_VERSION");
    println!("cargo:rerun-if-env-changed=MINO_APP_EXE");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir
        .parent()
        .expect("installer must live inside the repository")
        .to_path_buf();

    // The launcher executable that gets embedded into the installer.
    let exe = match std::env::var("MINO_APP_EXE") {
        Ok(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => root.join("target").join("release").join("mino-launcher.exe"),
    };
    println!("cargo:rerun-if-changed={}", exe.display());
    if !exe.is_file() {
        panic!(
            "Mino.exe не найден ({}). Сначала соберите основной лаунчер (cargo build --release) или задайте переменную MINO_APP_EXE.",
            exe.display()
        );
    }

    let version = find_version(&root);
    println!("cargo:rustc-env=MINO_VERSION={}", version);

    // Compress the launcher exe into a zip payload embedded into the installer.
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let payload = out_dir.join("mino_payload.zip");
    let file = File::create(&payload).expect("create payload zip");
    let mut zw = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zw.start_file("Mino.exe", options)
        .expect("start payload zip entry");
    let bytes = std::fs::read(&exe).expect("read Mino.exe");
    zw.write_all(&bytes).expect("write payload zip entry");
    zw.finish().expect("finish payload zip");
    drop(bytes);
    println!("cargo:rustc-env=MINO_PAYLOAD_ZIP={}", payload.display());

    tauri_build::build();
}
