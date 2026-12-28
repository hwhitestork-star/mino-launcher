//! Self-update: checks `latest.json` published on GitHub Releases, verifies an
//! Ed25519 signature, downloads the new `Mino.exe` and replaces the running
//! executable through a small helper mode (`Mino.exe --apply-update ...`).

use base64::Engine;
use futures_util::StreamExt;
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State};
use tokio::io::AsyncWriteExt;

use crate::{appdata_dir, AppState};

/// GitHub repository that hosts releases (`latest.json` + `Mino.exe`).
pub const UPDATE_REPO: &str = "hwhitestork-star/mino-launcher";
/// Ed25519 public key (base64, 32 bytes) used to verify `latest.json`.
/// The matching private key lives only in GitHub Actions secrets.
pub const UPDATE_PUBLIC_KEY: &str = "7Bym2mW6e94jkW8rfpJcHjzAAND/nUwhgMajzSZqr0E=";

const CREATE_NO_WINDOW: u32 = 0x08000000;
const CACHE_TTL: Duration = Duration::from_secs(600);

fn manifest_url() -> String {
    format!(
        "https://github.com/{}/releases/latest/download/latest.json",
        UPDATE_REPO
    )
}

fn updates_dir() -> Result<PathBuf, String> {
    let dir = appdata_dir()?.join("MinoLauncher").join("updates");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

// ---------------------------------------------------------------------------
// Manifest + signature
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    /// Version without the leading `v`, e.g. "1.2.0".
    pub version: String,
    /// Direct HTTPS URL of the new `Mino.exe`.
    pub url: String,
    /// Lowercase hex SHA-256 of the new exe.
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published_at: String,
    /// Base64 Ed25519 signature of `signing_payload(...)`.
    pub signature: String,
}

/// Canonical byte string that is signed and verified. `mino-sign` uses the
/// very same function, so the format can never drift between signer and app.
pub fn signing_payload(version: &str, url: &str, sha256: &str, size: u64, notes: &str) -> String {
    format!(
        "mino-update-v1\n{}\n{}\n{}\n{}\n{}",
        version, url, sha256, size, notes
    )
}

impl UpdateManifest {
    pub fn payload(&self) -> String {
        signing_payload(&self.version, &self.url, &self.sha256, self.size, &self.notes)
    }

    pub fn verify_signature(&self) -> bool {
        verify_signature(UPDATE_PUBLIC_KEY, self.payload().as_bytes(), &self.signature)
    }
}

fn b64() -> base64::engine::general_purpose::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// Generate an Ed25519 keypair. Returns `(private_pkcs8_base64, public_base64)`.
pub fn generate_update_keypair() -> Result<(String, String), String> {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| "Не удалось сгенерировать ключ обновлений".to_string())?;
    let key_pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| "Не удалось разобрать сгенерированный ключ".to_string())?;
    Ok((
        b64().encode(pkcs8.as_ref()),
        b64().encode(key_pair.public_key().as_ref()),
    ))
}

/// Sign arbitrary bytes with the base64 PKCS#8 private key.
pub fn sign_with_private_key(private_b64: &str, payload: &[u8]) -> Result<String, String> {
    let pkcs8 = b64()
        .decode(private_b64.trim())
        .map_err(|_| "Приватный ключ обновлений повреждён (не base64)".to_string())?;
    let key_pair = Ed25519KeyPair::from_pkcs8(&pkcs8)
        .map_err(|_| "Неверный приватный ключ обновлений".to_string())?;
    Ok(b64().encode(key_pair.sign(payload).as_ref()))
}

pub fn verify_signature(public_b64: &str, payload: &[u8], signature_b64: &str) -> bool {
    let Ok(pubkey) = b64().decode(public_b64.trim()) else {
        return false;
    };
    let Ok(sig) = b64().decode(signature_b64.trim()) else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, pubkey.as_slice())
        .verify(payload, sig.as_slice())
        .is_ok()
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, data);
    let mut out = String::with_capacity(digest.as_ref().len() * 2);
    for b in digest.as_ref() {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn parse_version(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .map(|part| {
            part.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

fn is_newer(latest: &str, current: &str) -> bool {
    let a = parse_version(latest);
    let b = parse_version(current);
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Shared state + network
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct UpdateShared {
    pub cache: Mutex<Option<(Instant, UpdateManifest)>>,
    pub busy: AtomicBool,
}

async fn fetch_manifest(shared: &Arc<UpdateShared>, force: bool) -> Result<UpdateManifest, String> {
    if !force {
        if let Some((at, manifest)) = shared.cache.lock().unwrap().clone() {
            if at.elapsed() < CACHE_TTL {
                return Ok(manifest);
            }
        }
    }
    let client = reqwest::Client::builder()
        .user_agent(format!("MinoLauncher/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(manifest_url())
        .header("Cache-Control", "no-cache")
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Нет связи с сервером обновлений: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Сервер обновлений вернул код {}",
            resp.status().as_u16()
        ));
    }
    let manifest: UpdateManifest = resp
        .json()
        .await
        .map_err(|e| format!("Некорректный файл обновления: {}", e))?;
    if !manifest.url.starts_with("https://") {
        return Err("Ссылка на обновление должна использовать HTTPS".to_string());
    }
    if !manifest.verify_signature() {
        return Err("Подпись обновления недействительна — обновление отклонено".to_string());
    }
    *shared.cache.lock().unwrap() = Some((Instant::now(), manifest.clone()));
    Ok(manifest)
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
pub struct UpdateCheck {
    pub current_version: String,
    pub latest_version: String,
    pub available: bool,
    pub notes: String,
    pub size: u64,
    pub published_at: String,
}

#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub async fn check_for_update(
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<UpdateCheck, String> {
    let manifest = fetch_manifest(&state.updater, force.unwrap_or(false)).await?;
    let current = env!("CARGO_PKG_VERSION").to_string();
    Ok(UpdateCheck {
        available: is_newer(&manifest.version, &current),
        latest_version: manifest.version.clone(),
        notes: manifest.notes.clone(),
        size: manifest.size,
        published_at: manifest.published_at.clone(),
        current_version: current,
    })
}

#[derive(Serialize, Clone)]
struct UpdateProgress {
    downloaded_mb: f64,
    total_mb: f64,
    percent: u8,
    done: bool,
}

fn emit_progress(app: &AppHandle, downloaded: u64, total: u64, done: bool) {
    let percent = if total > 0 {
        ((downloaded as f64 / total as f64) * 100.0).min(100.0).round() as u8
    } else {
        0
    };
    let _ = app.emit(
        "update-progress",
        UpdateProgress {
            downloaded_mb: downloaded as f64 / 1_048_576.0,
            total_mb: total as f64 / 1_048_576.0,
            percent,
            done,
        },
    );
}

#[tauri::command]
pub async fn download_and_install_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if state.updater.busy.swap(true, Ordering::SeqCst) {
        return Err("Обновление уже загружается".to_string());
    }
    let shared = state.updater.clone();
    let result: Result<String, String> = async {
        let manifest = fetch_manifest(&shared, true).await?;
        let current = env!("CARGO_PKG_VERSION").to_string();
        if !is_newer(&manifest.version, &current) {
            return Err("У вас уже установлена последняя версия".to_string());
        }

        let target = std::env::current_exe().map_err(|e| e.to_string())?;
        let target_dir = target
            .parent()
            .ok_or("Не удалось определить папку лаунчера")?
            .to_path_buf();
        // A running exe can be renamed only if its folder is writable: check
        // that up front, otherwise the user would lose the running launcher.
        let probe = target_dir.join(".mino-update-write-test");
        fs::write(&probe, b"ok").map_err(|_| {
            "Папка с Mino.exe защищена от записи. Переместите Mino.exe в папку с правами записи (например, на рабочий стол) и повторите обновление."
                .to_string()
        })?;
        let _ = fs::remove_file(&probe);

        let dir = updates_dir()?;
        let new_exe = dir.join(format!("Mino-{}.exe", manifest.version));
        let part = dir.join(format!("Mino-{}.exe.part", manifest.version));

        let client = reqwest::Client::builder()
            .user_agent(format!("MinoLauncher/{}", current))
            .timeout(Duration::from_secs(240))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(&manifest.url)
            .send()
            .await
            .map_err(|e| format!("Не удалось скачать обновление: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Не удалось скачать обновление (код {})",
                resp.status().as_u16()
            ));
        }
        let total = if manifest.size > 0 {
            manifest.size
        } else {
            resp.content_length().unwrap_or(0)
        };
        let mut stream = resp.bytes_stream();
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|e| e.to_string())?;
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Ошибка загрузки обновления: {}", e))?;
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            downloaded += chunk.len() as u64;
            if last_emit.elapsed() >= Duration::from_millis(120) {
                last_emit = Instant::now();
                emit_progress(&app, downloaded, total, false);
            }
        }
        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);
        emit_progress(&app, downloaded, total, true);

        if manifest.size > 0 && downloaded != manifest.size {
            let _ = fs::remove_file(&part);
            return Err(format!(
                "Размер скачанного обновления не совпадает ({} из {} байт)",
                downloaded, manifest.size
            ));
        }
        let data = fs::read(&part).map_err(|e| e.to_string())?;
        let hash = sha256_hex(&data);
        drop(data);
        if !hash.eq_ignore_ascii_case(manifest.sha256.trim()) {
            let _ = fs::remove_file(&part);
            return Err("Контрольная сумма обновления не совпадает — файл повреждён".to_string());
        }
        let _ = fs::remove_file(&new_exe);
        fs::rename(&part, &new_exe).map_err(|e| e.to_string())?;

        // The running exe is locked by Windows, so copy it to the updates
        // folder and use that copy as the helper which swaps the files.
        let helper = dir.join("Mino-updater.exe");
        let _ = fs::remove_file(&helper);
        fs::copy(&target, &helper)
            .map_err(|e| format!("Не удалось подготовить установщик обновления: {}", e))?;

        let mut cmd = Command::new(&helper);
        cmd.arg("--apply-update")
            .arg(std::process::id().to_string())
            .arg(&new_exe)
            .arg(&target);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn()
            .map_err(|e| format!("Не удалось запустить установщик обновления: {}", e))?;

        // Give the IPC response a moment to reach the UI, then close so the
        // helper can replace the executable.
        let app_exit = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(900));
            app_exit.exit(0);
        });
        Ok(format!(
            "Обновление {} загружено. Перезапуск…",
            manifest.version
        ))
    }
    .await;
    if result.is_err() {
        shared.busy.store(false, Ordering::SeqCst);
    }
    result
}

// ---------------------------------------------------------------------------
// Helper mode: `Mino.exe --apply-update <pid> <new_exe> <target_exe>`
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32)
            -> *mut c_void;
        fn GetExitCodeProcess(h_process: *mut c_void, lp_exit_code: *mut u32) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    /// True while the process with `pid` is still running.
    pub fn process_alive(pid: u32) -> bool {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        if pid == 0 {
            return false;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn process_alive(_pid: u32) -> bool {
        false
    }
}

fn helper_log(msg: &str) {
    let Ok(dir) = updates_dir() else { return };
    let path = dir.join("update.log");
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {}", secs, msg);
    }
}

fn spawn_target(target: &Path) -> std::io::Result<std::process::Child> {
    Command::new(target).spawn()
}

/// If the process was started by the updater helper, apply the update and
/// return the process exit code; otherwise return `None`.
pub fn run_update_helper(args: &[String]) -> Option<i32> {
    let pos = args.iter().position(|a| a == "--apply-update")?;
    let pid: u32 = args.get(pos + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let new_exe = PathBuf::from(args.get(pos + 2)?);
    let target = PathBuf::from(args.get(pos + 3)?);
    Some(apply_update(pid, &new_exe, &target))
}

fn apply_update(parent_pid: u32, new_exe: &Path, target: &Path) -> i32 {
    helper_log(&format!(
        "start: parent={} new={} target={}",
        parent_pid,
        new_exe.display(),
        target.display()
    ));
    // 1. Wait until the old launcher process has exited.
    for _ in 0..100 {
        if !win::process_alive(parent_pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_millis(400));

    let backup = PathBuf::from(format!("{}.bak", target.to_string_lossy()));
    let _ = fs::remove_file(&backup);

    // 2. Old exe -> .bak (retry: antivirus / file handles may hold it briefly).
    let mut renamed = false;
    for _ in 0..40 {
        if fs::rename(target, &backup).is_ok() {
            renamed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if !renamed {
        helper_log("rename of old exe failed; aborting update");
        let _ = spawn_target(target);
        return 1;
    }

    // 3. Put the new exe in place.
    if let Err(e) = fs::copy(new_exe, target) {
        helper_log(&format!("copy of new exe failed: {}; restoring backup", e));
        let _ = fs::remove_file(target);
        let _ = fs::rename(&backup, target);
        let _ = spawn_target(target);
        return 1;
    }
    let _ = fs::remove_file(new_exe);

    // 4. Start the new version and watch it for a few seconds; if it exits
    // right away (crash, broken build), roll back to the backup.
    let mut child = match spawn_target(target) {
        Ok(c) => c,
        Err(e) => {
            helper_log(&format!("spawn of new exe failed: {}; restoring backup", e));
            let _ = fs::remove_file(target);
            let _ = fs::rename(&backup, target);
            let _ = spawn_target(target);
            return 1;
        }
    };
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut crashed = false;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                crashed = true;
                helper_log(&format!("new exe exited early: {:?}", status));
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(250)),
            Err(e) => {
                crashed = true;
                helper_log(&format!("try_wait error: {}", e));
                break;
            }
        }
    }
    if crashed {
        for _ in 0..20 {
            if fs::remove_file(target).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let mut restored = false;
        for _ in 0..20 {
            if fs::rename(&backup, target).is_ok() {
                restored = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        helper_log(&format!("rollback after crash: restored={}", restored));
        if restored {
            let _ = spawn_target(target);
        }
        return 1;
    }
    helper_log("update applied successfully");
    0
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(is_newer("1.2.1", "1.2.0"));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(is_newer("2.0", "1.99.99"));
        assert!(!is_newer("1.2.0", "1.2.0"));
        assert!(!is_newer("1.1.9", "1.2.0"));
        assert!(!is_newer("v1.2.0", "1.2.0"));
    }

    #[test]
    fn signature_roundtrip_and_tamper_detection() {
        let (private, public) = generate_update_keypair().unwrap();
        let payload = signing_payload(
            "1.2.0",
            "https://github.com/example/repo/releases/download/v1.2.0/Mino.exe",
            "abc123",
            12345,
            "Заметки",
        );
        let sig = sign_with_private_key(&private, payload.as_bytes()).unwrap();
        assert!(verify_signature(&public, payload.as_bytes(), &sig));
        assert!(!verify_signature(
            &public,
            b"tampered payload",
            &sig
        ));
        let mut broken = sig.clone();
        broken.pop();
        assert!(!verify_signature(&public, payload.as_bytes(), &broken));
    }
}
