//! Release helper for Mino's self-updater.
//!
//!   mino-sign generate <out_dir>
//!       Creates update_private_key.txt / update_public_key.txt in <out_dir>.
//!
//!   mino-sign manifest --key-file <path> --version 1.2.0 --sha256 <hex>
//!                       --size <bytes> [--url <https url>] [--notes <text>]
//!                       [--notes-file <path>] [--published-at <iso>] --out latest.json
//!       Builds a signed `latest.json` manifest. The private key is taken from
//!       --key-file or from the UPDATE_PRIVATE_KEY environment variable.
//!
//!   mino-sign verify <latest.json>
//!       Verifies a manifest against the public key embedded in the app.

use mino_launcher_lib::updater::{
    generate_update_keypair, sign_with_private_key, signing_payload, UpdateManifest, UPDATE_REPO,
};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn usage() -> ! {
    eprintln!(
        "Usage:\n  mino-sign generate <out_dir>\n  mino-sign manifest --key-file <path> --version <v> --sha256 <hex> --size <n> [--url <u>] [--notes <text>] [--notes-file <path>] [--published-at <iso>] --out <latest.json>\n  mino-sign verify <latest.json>"
    );
    std::process::exit(2);
}

fn parse_flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn cmd_generate(args: &[String]) -> Result<(), String> {
    let out_dir = PathBuf::from(args.get(2).ok_or("не указана папка для ключей")?);
    let (private, public) = generate_update_keypair()?;
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let private_path = out_dir.join("update_private_key.txt");
    let public_path = out_dir.join("update_public_key.txt");
    fs::write(&private_path, format!("{}\n", private)).map_err(|e| e.to_string())?;
    fs::write(&public_path, format!("{}\n", public)).map_err(|e| e.to_string())?;
    println!("PUBLIC_KEY={}", public);
    println!("private_key_file={}", private_path.display());
    println!("public_key_file={}", public_path.display());
    Ok(())
}

fn cmd_manifest(args: &[String]) -> Result<(), String> {
    let key = if let Some(path) = parse_flag(args, "--key-file") {
        fs::read_to_string(&path)
            .map_err(|e| format!("Не удалось прочитать ключ {}: {}", path, e))?
            .trim()
            .to_string()
    } else {
        std::env::var("UPDATE_PRIVATE_KEY")
            .map_err(|_| "Не задан приватный ключ (--key-file или UPDATE_PRIVATE_KEY)".to_string())?
            .trim()
            .to_string()
    };
    if key.is_empty() {
        return Err("Приватный ключ пустой".to_string());
    }

    let version = parse_flag(args, "--version")
        .ok_or("не указан --version")?
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let sha256 = parse_flag(args, "--sha256")
        .ok_or("не указан --sha256")?
        .trim()
        .to_lowercase();
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("--sha256 должен быть 64-символьной hex-строкой".to_string());
    }
    let size: u64 = parse_flag(args, "--size")
        .ok_or("не указан --size")?
        .trim()
        .parse()
        .map_err(|_| "--size должен быть числом".to_string())?;
    let url = parse_flag(args, "--url").unwrap_or_else(|| {
        format!(
            "https://github.com/{}/releases/download/v{}/Mino.exe",
            UPDATE_REPO, version
        )
    });
    if !url.starts_with("https://") {
        return Err("--url должен начинаться с https://".to_string());
    }
    let notes = if let Some(path) = parse_flag(args, "--notes-file") {
        fs::read_to_string(&path)
            .map_err(|_| format!("Не удалось прочитать {}", path))?
            .trim()
            .to_string()
    } else {
        parse_flag(args, "--notes").unwrap_or_default()
    };
    let published_at = parse_flag(args, "--published-at").unwrap_or_else(now_rfc3339);
    let out = PathBuf::from(parse_flag(args, "--out").ok_or("не указан --out")?);

    let payload = signing_payload(&version, &url, &sha256, size, &notes);
    let signature = sign_with_private_key(&key, payload.as_bytes())?;
    let manifest = UpdateManifest {
        version: version.clone(),
        url: url.clone(),
        sha256: sha256.clone(),
        size,
        notes,
        published_at: published_at.clone(),
        signature,
    };
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    fs::write(&out, format!("{}\n", json)).map_err(|e| e.to_string())?;
    println!("manifest={}", out.display());
    println!("version={}", version);
    println!("url={}", url);
    println!("size={}", size);
    println!("sha256={}", sha256);
    println!("published_at={}", published_at);
    Ok(())
}

fn cmd_verify(args: &[String]) -> Result<(), String> {
    let path = args.get(2).ok_or("не указан файл latest.json")?;
    let raw =
        fs::read_to_string(path).map_err(|e| format!("Не удалось прочитать {}: {}", path, e))?;
    let manifest: UpdateManifest =
        serde_json::from_str(&raw).map_err(|e| format!("Некорректный JSON: {}", e))?;
    if !manifest.url.starts_with("https://") {
        return Err("URL обновления должен начинаться с https://".to_string());
    }
    if !manifest.verify_signature() {
        return Err("Подпись не совпадает со встроенным публичным ключом".to_string());
    }
    println!(
        "signature ok: version {} ({} bytes, sha256 {})",
        manifest.version, manifest.size, manifest.sha256
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let result = match args.get(1).map(|s| s.as_str()) {
        Some("generate") => cmd_generate(&args),
        Some("manifest") => cmd_manifest(&args),
        Some("verify") => cmd_verify(&args),
        _ => usage(),
    };
    if let Err(err) = result {
        eprintln!("mino-sign error: {}", err);
        std::process::exit(1);
    }
}
