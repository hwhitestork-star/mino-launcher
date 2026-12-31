//! Online play helpers: Radmin VPN detection, LAN world discovery, LAN
//! firewall rules, Minecraft server list integration and a local dedicated
//! server launcher (vanilla + Forge 1.20.1-style installer).

use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::UdpSocket;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::State;

use crate::AppState;

const CREATE_NO_WINDOW: u32 = 0x08000000;
const USER_AGENT: &str = "MinoLauncher/1.0.0 (hevik)";
const MAX_LOG_LINES: usize = 400;

fn appdata_dir() -> Result<PathBuf, String> {
    std::env::var("APPDATA")
        .or_else(|_| std::env::var("LOCALAPPDATA"))
        .map(PathBuf::from)
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Local server state
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize)]
pub struct ServerRuntime {
    pub status: String, // stopped | installing | starting | running | stopping | error
    pub version: String,
    pub port: u16,
    pub pid: Option<u32>,
    pub error: Option<String>,
    pub log: Vec<String>,
}

impl Default for ServerRuntime {
    fn default() -> Self {
        Self {
            status: "stopped".to_string(),
            version: String::new(),
            port: 0,
            pid: None,
            error: None,
            log: Vec::new(),
        }
    }
}

pub struct ServerShared {
    pub runtime: Mutex<ServerRuntime>,
    pub child: Mutex<Option<Child>>,
    pub stdin: Mutex<Option<ChildStdin>>,
    /// Cached "is a Minecraft client launched by Mino currently running?" probe.
    pub game_probe: Mutex<Option<(Instant, bool)>>,
    /// Cached network adapter snapshot (ipconfig is relatively slow).
    pub net_cache: Mutex<Option<(Instant, NetworkInfo)>>,
}

impl Default for ServerShared {
    fn default() -> Self {
        Self {
            runtime: Mutex::new(ServerRuntime::default()),
            child: Mutex::new(None),
            stdin: Mutex::new(None),
            game_probe: Mutex::new(None),
            net_cache: Mutex::new(None),
        }
    }
}

fn trim_log(log: &mut Vec<String>) {
    if log.len() > MAX_LOG_LINES {
        let excess = log.len() - MAX_LOG_LINES;
        log.drain(0..excess);
    }
}

fn push_log_any(shared: &Arc<ServerShared>, line: &str) {
    let mut rt = shared.runtime.lock().unwrap();
    rt.log.push(line.to_string());
    trim_log(&mut rt.log);
}

fn handle_server_line(shared: &Arc<ServerShared>, pid: u32, line: String) {
    let mut rt = shared.runtime.lock().unwrap();
    if rt.pid != Some(pid) {
        return;
    }
    let lower = line.to_lowercase();
    if (rt.status == "starting" || rt.status == "installing")
        && lower.contains("done (")
        && lower.contains("for help")
    {
        rt.status = "running".to_string();
        rt.error = None;
    }
    if lower.contains("failed to bind to port")
        || lower.contains("perhaps a server is already running")
        || lower.contains("address already in use")
    {
        rt.error = Some(
            "Порт занят: возможно, сервер уже запущен или порт использует другая программа."
                .to_string(),
        );
    }
    rt.log.push(line);
    trim_log(&mut rt.log);
}

fn spawn_reader<R: Read + Send + 'static>(reader: R, shared: Arc<ServerShared>, pid: u32) {
    std::thread::spawn(move || {
        let buf = BufReader::new(reader);
        for line in buf.lines().map_while(Result::ok) {
            handle_server_line(&shared, pid, line);
        }
    });
}

/// Build a clear, actionable error for the most common dedicated-server
/// failures (e.g. a client-only mod crashed during Forge mod loading).
fn friendly_server_error(log: &[String]) -> Option<String> {
    let dist_failure = log
        .iter()
        .any(|l| l.contains("for invalid dist DEDICATED_SERVER"));
    let mod_loading_failed = log.iter().any(|l| l.contains("Mod Loading has failed"));
    if !dist_failure && !mod_loading_failed {
        return None;
    }
    let mut files: Vec<String> = Vec::new();
    for line in log {
        if let Some(pos) = line.find("Mod File:") {
            let path = line[pos + "Mod File:".len()..].trim();
            if let Some(name) = path.rsplit(['/', '\\']).next() {
                let name = name.trim().to_string();
                if !name.is_empty() && !files.contains(&name) {
                    files.push(name);
                }
            }
        }
    }
    let detail = if files.is_empty() {
        String::new()
    } else {
        format!(" (проблемный мод: {})", files.join(", "))
    };
    Some(format!(
        "Выделенный сервер не смог загрузить моды{}: один из модов не поддерживает работу без клиента игры. Используйте способ 1 «Открыть свой мир для сети» — он работает с любыми модами и сборками. Подробности — в логе ниже.",
        detail
    ))
}

fn spawn_waiter(shared: Arc<ServerShared>, pid: u32) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        let exited = {
            let mut guard = shared.child.lock().unwrap();
            match guard.as_mut() {
                Some(ch) if ch.id() == pid => match ch.try_wait() {
                    Ok(Some(status)) => Some(status.code()),
                    Ok(None) => None,
                    Err(_) => Some(None),
                },
                _ => break,
            }
        };
        if let Some(code) = exited {
            {
                let mut guard = shared.child.lock().unwrap();
                if guard.as_ref().map(|c| c.id()) == Some(pid) {
                    *guard = None;
                }
            }
            shared.stdin.lock().unwrap().take();
            let mut rt = shared.runtime.lock().unwrap();
            if rt.pid == Some(pid) {
                rt.pid = None;
                let was_stopping = rt.status == "stopping";
                if rt.status == "running" || was_stopping {
                    rt.status = "stopped".to_string();
                } else {
                    rt.status = "error".to_string();
                    if rt.error.is_none() {
                        rt.error = friendly_server_error(&rt.log).or_else(|| {
                            Some(format!(
                                "Сервер завершился с кодом {:?}. Подробности — в логе ниже.",
                                code
                            ))
                        });
                    }
                }
                rt.log
                    .push(format!("[Mino] Процесс сервера завершён (код {:?})", code));
                trim_log(&mut rt.log);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Server properties / EULA
// ---------------------------------------------------------------------------

fn escape_prop_value(v: &str) -> String {
    let mut out = String::new();
    for ch in v.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' => out.push(' '),
            c if (c as u32) > 0x7e || (c as u32) < 0x20 => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04X}", unit));
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn update_server_properties(path: &Path, values: &[(&str, String)]) -> Result<(), String> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();
    for (key, value) in values {
        let prefix = format!("{}=", key);
        let new_line = format!("{}={}", key, escape_prop_value(value));
        if let Some(pos) = lines.iter().position(|l| l.trim_start().starts_with(&prefix)) {
            lines[pos] = new_line;
        } else {
            lines.push(new_line);
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    fs::write(path, text).map_err(|e| e.to_string())
}

fn write_server_config(
    server_dir: &Path,
    port: u16,
    max_players: u32,
    motd: &str,
) -> Result<(), String> {
    fs::write(
        server_dir.join("eula.txt"),
        "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\neula=true\n",
    )
    .map_err(|e| e.to_string())?;

    let motd = if motd.trim().is_empty() {
        "Mino Server"
    } else {
        motd.trim()
    };
    let values: Vec<(&str, String)> = vec![
        ("online-mode", "false".to_string()),
        ("server-ip", String::new()),
        ("server-port", port.to_string()),
        ("max-players", max_players.to_string()),
        ("motd", motd.to_string()),
        // network / performance tuning for a small friend server
        ("view-distance", "8".to_string()),
        ("simulation-distance", "6".to_string()),
        ("network-compression-threshold", "256".to_string()),
        ("enable-status", "true".to_string()),
        ("allow-flight", "true".to_string()),
        ("enforce-secure-profile", "false".to_string()),
        ("spawn-protection", "0".to_string()),
        ("white-list", "false".to_string()),
        ("pvp", "true".to_string()),
        ("prevent-proxy-connections", "false".to_string()),
    ];
    update_server_properties(&server_dir.join("server.properties"), &values)
}

fn sanitize_dir_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn tail_chars(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.trim().to_string()
    } else {
        chars[chars.len() - max..].iter().collect::<String>().trim().to_string()
    }
}

fn copy_dir_missing(src: &Path, dst: &Path, depth: usize) {
    if depth > 6 {
        return;
    }
    let _ = fs::create_dir_all(dst);
    let Ok(rd) = fs::read_dir(src) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let d = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_missing(&p, &d, depth + 1);
        } else if p.is_file() && !d.exists() {
            let _ = fs::copy(&p, &d);
        }
    }
}

/// Copy missing or changed files from `src` to `dst` recursively (used for
/// TACZ gun packs, which must be identical on the server and clients).
fn sync_dir_tree(src: &Path, dst: &Path, depth: usize, copied: &mut usize) {
    if depth > 8 {
        return;
    }
    let _ = fs::create_dir_all(dst);
    let Ok(rd) = fs::read_dir(src) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let d = dst.join(entry.file_name());
        if p.is_dir() {
            sync_dir_tree(&p, &d, depth + 1, copied);
        } else if p.is_file() {
            let src_len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let need = match fs::metadata(&d) {
                Ok(m) => m.len() != src_len,
                Err(_) => true,
            };
            if need && fs::copy(&p, &d).is_ok() {
                *copied += 1;
            }
        }
    }
}

const LAN_OFFLINE_MOD_FILENAME: &str = "mino-lan-offline-1.20.1.jar";
const LAN_OFFLINE_MOD_BYTES: &[u8] =
    include_bytes!("../companion/lan-offline/mino-lan-offline-1.20.1-1.0.0.jar");

/// Ensure the Forge 1.20.1 companion mod that switches the singleplayer/LAN
/// integrated server to offline mode is present before launching. For other
/// versions the managed file is removed so it can never break another loader
/// or Minecraft version.
pub fn ensure_lan_offline_mod(mc_dir: &Path, version_id: &str) {
    let mods_dir = mc_dir.join("mods");
    let path = mods_dir.join(LAN_OFFLINE_MOD_FILENAME);
    let lname = version_id.to_lowercase();
    let supported = lname.contains("forge") && lname.contains("1.20.1");
    if !supported {
        let _ = fs::remove_file(&path);
        return;
    }
    let fresh = fs::read(&path)
        .map(|bytes| bytes.as_slice() == LAN_OFFLINE_MOD_BYTES)
        .unwrap_or(false);
    if fresh {
        return;
    }
    let _ = fs::create_dir_all(&mods_dir);
    let tmp = mods_dir.join("mino-lan-offline-1.20.1.jar.tmp");
    if fs::write(&tmp, LAN_OFFLINE_MOD_BYTES).is_ok() {
        let _ = fs::rename(&tmp, &path).or_else(|_| {
            let _ = fs::remove_file(&path);
            fs::rename(&tmp, &path)
        });
    }
}

fn sync_server_mods(mc_dir: &Path, server_dir: &Path, shared: &Arc<ServerShared>) {
    let src_mods = mc_dir.join("mods");
    let dst_mods = server_dir.join("mods");
    let _ = fs::create_dir_all(&dst_mods);
    // Known client-only mods that must not be loaded by a dedicated server.
    const SKIP: &[&str] = &[
        "embeddium",
        "customskinloader",
        "diorama",
        "player-animation-lib",
        LAN_OFFLINE_MOD_FILENAME,
    ];
    // The LAN offline-mode companion is only for the integrated server; a
    // dedicated server uses online-mode=false from server.properties directly.
    if let Ok(rd) = fs::read_dir(&dst_mods) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("mino-lan-offline") && name.ends_with(".jar") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let mut copied = 0usize;
    if let Ok(rd) = fs::read_dir(&src_mods) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lname = name.to_lowercase();
            if !lname.ends_with(".jar") {
                continue;
            }
            if SKIP.iter().any(|s| lname.contains(s)) {
                push_log_any(shared, &format!("[Mino] Пропущен клиентский мод: {}", name));
                continue;
            }
            let dst = dst_mods.join(&name);
            let src_len = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let need = match fs::metadata(&dst) {
                Ok(m) => m.len() != src_len,
                Err(_) => true,
            };
            if need && fs::copy(&p, &dst).is_ok() {
                copied += 1;
            }
        }
    }
    push_log_any(
        shared,
        &format!(
            "[Mino] Моды для сервера синхронизированы из .minecraft/mods (обновлено: {})",
            copied
        ),
    );
    let src_cfg = mc_dir.join("config");
    if src_cfg.is_dir() {
        copy_dir_missing(&src_cfg, &server_dir.join("config"), 0);
    }
    // TACZ 1.1+ loads gun packs from the `tacz` folder in the game directory;
    // the dedicated server needs the same packs as the clients.
    let src_tacz = mc_dir.join("tacz");
    if src_tacz.is_dir() {
        let mut copied_tacz = 0usize;
        sync_dir_tree(&src_tacz, &server_dir.join("tacz"), 0, &mut copied_tacz);
        if copied_tacz > 0 {
            push_log_any(
                shared,
                &format!(
                    "[Mino] Наборы оружия TACZ синхронизированы (файлов: {})",
                    copied_tacz
                ),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Process launching
// ---------------------------------------------------------------------------

async fn prepare_and_spawn_server(
    app: &tauri::AppHandle,
    shared: &Arc<ServerShared>,
    base_dir: &Path,
    mc_dir: &Path,
    server_dir: &Path,
    version_id: &str,
    port: u16,
    max_players: u32,
    ram_mb: u32,
    motd: &str,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| e.to_string())?;

    let lower = version_id.to_lowercase();
    let forge_idx = lower.find("-forge-");
    let is_fabric = lower.starts_with("fabric-") || lower.contains("-fabric");
    if is_fabric && forge_idx.is_none() {
        return Err(
            "Для Fabric-сборки используйте способ «Открыть мир для сети»: он поднимает сервер вместе с вашими модами автоматически."
                .to_string(),
        );
    }

    let mut cmd: Command;
    if let Some(idx) = forge_idx {
        let base = version_id[..idx].to_string();
        let forge = version_id[idx + 7..].to_string();
        push_log_any(
            shared,
            &format!(
                "[Mino] Подготовка Forge-сервера {} для Minecraft {}...",
                forge, base
            ),
        );
        let java_exe =
            crate::mc_runner::ensure_java_for_version(app, &client, base_dir, mc_dir, &base).await?;
        let win_args_rel = format!(
            "libraries/net/minecraftforge/forge/{}-{}/win_args.txt",
            base, forge
        );
        let win_args = server_dir.join(&win_args_rel);

        if !win_args.exists() {
            let installer_name = format!("forge-{}-{}-installer.jar", base, forge);
            let downloads = base_dir.join("downloads");
            fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
            let installer = downloads.join(&installer_name);
            if !installer.exists() {
                let url = format!(
                    "https://maven.minecraftforge.net/net/minecraftforge/forge/{0}-{1}/{2}",
                    base, forge, installer_name
                );
                crate::mc_runner::download_file_atomic(
                    app,
                    &client,
                    &url,
                    &installer,
                    &format!("Скачивание установщика Forge-сервера {}...", forge),
                )
                .await?;
            }
            push_log_any(
                shared,
                &format!(
                    "[Mino] Установка Forge-сервера {} (скачивание библиотек, это может занять несколько минут)...",
                    forge
                ),
            );
            let mut icmd = tokio::process::Command::new(&java_exe);
            icmd.arg("-jar")
                .arg(&installer)
                .arg("--installServer")
                .current_dir(server_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            icmd.creation_flags(CREATE_NO_WINDOW);
            let output = match tokio::time::timeout(Duration::from_secs(1200), icmd.output()).await
            {
                Err(_) => {
                    return Err(
                        "Установка Forge-сервера заняла слишком много времени и была прервана"
                            .to_string(),
                    )
                }
                Ok(Err(e)) => {
                    return Err(format!(
                        "Не удалось запустить установщик Forge-сервера: {}",
                        e
                    ))
                }
                Ok(Ok(o)) => o,
            };
            let mut text = String::from_utf8_lossy(&output.stdout).to_string();
            if !output.stderr.is_empty() {
                text.push('\n');
                text.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            let lines: Vec<&str> = text.lines().collect();
            for line in lines.iter().rev().take(12).collect::<Vec<_>>().into_iter().rev() {
                push_log_any(shared, line);
            }
            let _ = fs::remove_file(&installer);
            if !win_args.exists() {
                return Err(format!(
                    "Не удалось установить Forge-сервер {}. {}",
                    forge,
                    tail_chars(&text, 500)
                ));
            }
        }

        sync_server_mods(mc_dir, server_dir, shared);

        // Configure JVM args through Forge's standard args file.
        let jvm_args_path = server_dir.join("user_jvm_args.txt");
        let jvm_content = format!(
            "-Xms512M\n-Xmx{}M\n-XX:+UnlockExperimentalVMOptions\n-XX:+UseG1GC\n-XX:G1NewSizePercent=20\n-XX:G1ReservePercent=20\n-XX:MaxGCPauseMillis=50\n-XX:+ParallelRefProcEnabled\n-Djava.net.preferIPv4Stack=true\n-Djava.net.preferIPv4Addresses=true\n-Dlog4j2.formatMsgNoLookups=true\n",
            ram_mb
        );
        fs::write(&jvm_args_path, jvm_content).map_err(|e| e.to_string())?;

        write_server_config(server_dir, port, max_players, motd)?;

        let mut c = Command::new(&java_exe);
        c.current_dir(server_dir)
            .arg("@user_jvm_args.txt")
            .arg(format!("@{}", win_args_rel))
            .arg("nogui");
        cmd = c;
    } else {
        push_log_any(
            shared,
            &format!("[Mino] Подготовка сервера Minecraft {}...", version_id),
        );
        let java_exe =
            crate::mc_runner::ensure_java_for_version(app, &client, base_dir, mc_dir, version_id)
                .await?;
        let url =
            crate::mc_runner::server_download_info(app, &client, mc_dir, version_id).await?;
        let jar = server_dir.join("server.jar");
        let need_dl = match fs::metadata(&jar) {
            Ok(m) => m.len() < 100_000,
            Err(_) => true,
        };
        if need_dl {
            crate::mc_runner::download_file_atomic(
                app,
                &client,
                &url,
                &jar,
                &format!("Скачивание сервера Minecraft {}...", version_id),
            )
            .await?;
        }

        write_server_config(server_dir, port, max_players, motd)?;

        let mut c = Command::new(&java_exe);
        c.current_dir(server_dir)
            .arg("-Xms512M")
            .arg(format!("-Xmx{}M", ram_mb))
            .arg("-XX:+UseG1GC")
            .arg("-XX:+ParallelRefProcEnabled")
            .arg("-Djava.net.preferIPv4Stack=true")
            .arg("-Djava.net.preferIPv4Addresses=true")
            .arg("-Dlog4j2.formatMsgNoLookups=true")
            .arg("-jar")
            .arg("server.jar")
            .arg("nogui");
        cmd = c;
    }

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить сервер: {}", e))?;
    let pid = child.id();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    *shared.stdin.lock().unwrap() = stdin;
    *shared.child.lock().unwrap() = Some(child);
    {
        let mut rt = shared.runtime.lock().unwrap();
        rt.pid = Some(pid);
        rt.status = "starting".to_string();
        rt.error = None;
        rt.log
            .push("[Mino] Сервер запускается, ожидаем готовности...".to_string());
        trim_log(&mut rt.log);
    }
    if let Some(out) = stdout {
        spawn_reader(out, shared.clone(), pid);
    }
    if let Some(err) = stderr {
        spawn_reader(err, shared.clone(), pid);
    }
    spawn_waiter(shared.clone(), pid);
    Ok(())
}

#[tauri::command]
pub async fn start_local_server(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    version_id: String,
    port: u16,
    max_players: u32,
    ram_mb: u32,
    motd: String,
) -> Result<ServerRuntime, String> {
    let shared = state.server.clone();
    let version_id = version_id.trim().to_string();
    if version_id.is_empty() {
        return Err("Не выбрана версия для локального сервера".to_string());
    }
    if port < 1024 {
        return Err("Порт должен быть в диапазоне 1024–65535".to_string());
    }
    {
        let rt = shared.runtime.lock().unwrap();
        if matches!(
            rt.status.as_str(),
            "installing" | "starting" | "running" | "stopping"
        ) {
            return Err("Локальный сервер уже запущен или запускается".to_string());
        }
    }

    let ram = ram_mb.clamp(512, 16384);
    let max_players = max_players.clamp(1, 50);
    let base_dir = appdata_dir()?.join("MinoLauncher");
    let mc_dir = appdata_dir()?.join(".minecraft");
    let server_dir = base_dir.join("servers").join(sanitize_dir_name(&version_id));
    fs::create_dir_all(&server_dir).map_err(|e| e.to_string())?;

    {
        let mut rt = shared.runtime.lock().unwrap();
        *rt = ServerRuntime {
            status: "installing".to_string(),
            version: version_id.clone(),
            port,
            pid: None,
            error: None,
            log: vec![format!(
                "[Mino] Подготовка локального сервера {} на порту {}...",
                version_id, port
            )],
        };
    }

    if let Err(err) = prepare_and_spawn_server(
        &app,
        &shared,
        &base_dir,
        &mc_dir,
        &server_dir,
        &version_id,
        port,
        max_players,
        ram,
        &motd,
    )
    .await
    {
        let mut rt = shared.runtime.lock().unwrap();
        if rt.pid.is_none() && rt.status != "stopping" {
            rt.status = "error".to_string();
            rt.error = Some(err.clone());
            rt.log.push(format!("[Mino] Ошибка: {}", err));
            trim_log(&mut rt.log);
        }
        return Err(err);
    }

    let snapshot = shared.runtime.lock().unwrap().clone();
    Ok(snapshot)
}

#[tauri::command]
pub fn stop_local_server(state: State<'_, AppState>) -> Result<ServerRuntime, String> {
    let shared = state.server.clone();
    let pid = {
        let rt = shared.runtime.lock().unwrap();
        if rt.pid.is_none() {
            return Ok(rt.clone());
        }
        rt.pid
    };
    {
        let mut rt = shared.runtime.lock().unwrap();
        if matches!(rt.status.as_str(), "running" | "starting") {
            rt.status = "stopping".to_string();
            rt.log
                .push("[Mino] Остановка сервера (команда stop)...".to_string());
            trim_log(&mut rt.log);
        }
    }
    if let Some(stdin) = shared.stdin.lock().unwrap().as_mut() {
        let _ = stdin.write_all(b"stop\n");
        let _ = stdin.flush();
    }
    // Force-kill if graceful shutdown takes longer than 10 seconds.
    if let Some(pid_target) = pid {
        let shared_clone = shared.clone();
        std::thread::spawn(move || {
            for _ in 0..40 {
                std::thread::sleep(Duration::from_millis(250));
                let done = {
                    let rt = shared_clone.runtime.lock().unwrap();
                    rt.pid != Some(pid_target)
                };
                if done {
                    return;
                }
            }
            let mut guard = shared_clone.child.lock().unwrap();
            if let Some(ch) = guard.as_mut() {
                if ch.id() == pid_target {
                    let _ = ch.kill();
                }
            }
        });
    }
    let snapshot = shared.runtime.lock().unwrap().clone();
    Ok(snapshot)
}

#[tauri::command]
pub fn open_local_server_folder(version_id: String) -> Result<String, String> {
    let dir = appdata_dir()?
        .join("MinoLauncher")
        .join("servers")
        .join(sanitize_dir_name(version_id.trim()));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Command::new("explorer")
        .arg(&dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

// ---------------------------------------------------------------------------
// Network detection (Radmin VPN, LAN IP, hostname)
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Default)]
pub struct AdapterInfo {
    pub name: String,
    pub ipv4: Vec<String>,
}

#[derive(Clone, Serialize, Default)]
pub struct NetworkInfo {
    pub radmin_ip: Option<String>,
    pub local_ip: Option<String>,
    pub hostname: String,
    pub adapters: Vec<AdapterInfo>,
}

fn is_valid_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u16>().map(|n| n <= 255).unwrap_or(false))
}

fn parse_ipconfig(text: &str) -> Vec<AdapterInfo> {
    let mut adapters: Vec<AdapterInfo> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if !indented {
            if line.trim_end().ends_with(':') {
                let name = line.trim_end().trim_end_matches(':').trim().to_string();
                adapters.push(AdapterInfo {
                    name,
                    ipv4: Vec::new(),
                });
            }
            continue;
        }
        if let Some(ad) = adapters.last_mut() {
            if line.contains("IPv4") {
                if let Some(pos) = line.rfind(':') {
                    let ip = line[pos + 1..].trim();
                    let ip = ip.split('(').next().unwrap_or(ip).trim();
                    if is_valid_ipv4(ip) {
                        ad.ipv4.push(ip.to_string());
                    }
                }
            }
        }
    }
    adapters
}

fn default_route_local_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()? {
        std::net::SocketAddr::V4(v4) if !v4.ip().is_loopback() => Some(v4.ip().to_string()),
        _ => None,
    }
}

fn detect_network() -> NetworkInfo {
    let adapters = Command::new("ipconfig")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .map(|o| parse_ipconfig(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let radmin_ip = adapters
        .iter()
        .find(|a| a.name.to_lowercase().contains("radmin"))
        .and_then(|a| a.ipv4.first().cloned())
        .or_else(|| {
            adapters
                .iter()
                .flat_map(|a| a.ipv4.iter())
                .find(|ip| ip.starts_with("26."))
                .cloned()
        });

    let local_ip = default_route_local_ip().or_else(|| {
        const VIRTUAL: &[&str] = &[
            "radmin",
            "loopback",
            "virtualbox",
            "vmware",
            "hyper-v",
            "vethernet",
            "wsl",
            "tailscale",
            "zerotier",
            "hamachi",
            "teredo",
            "isatap",
            "tunnel",
        ];
        adapters
            .iter()
            .filter(|a| {
                let n = a.name.to_lowercase();
                !VIRTUAL.iter().any(|v| n.contains(v))
            })
            .flat_map(|a| a.ipv4.iter())
            .find(|ip| !ip.starts_with("169.254.") && !ip.starts_with("26."))
            .cloned()
    });

    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".to_string());
    NetworkInfo {
        radmin_ip,
        local_ip,
        hostname,
        adapters,
    }
}

fn cached_network(shared: &Arc<ServerShared>) -> NetworkInfo {
    {
        let guard = shared.net_cache.lock().unwrap();
        if let Some((at, ref info)) = *guard {
            if at.elapsed() < Duration::from_secs(5) {
                return info.clone();
            }
        }
    }
    let info = detect_network();
    *shared.net_cache.lock().unwrap() = Some((Instant::now(), info.clone()));
    info
}

/// Check whether a Minecraft client launched from Mino's own Java runtime is
/// still running. Needed because the launcher may be reopened while the game
/// (launched earlier) is still active — e.g. with "close launcher on launch".
fn detect_running_mc_client() -> bool {
    let runtime_dir = match appdata_dir() {
        Ok(d) => d
            .join("MinoLauncher")
            .join("runtime")
            .to_string_lossy()
            .to_lowercase(),
        Err(_) => return false,
    };
    let ps = "$ErrorActionPreference='SilentlyContinue'; Get-Process -Name javaw -ErrorAction SilentlyContinue | ForEach-Object { $_.Path }";
    let output = match Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => o,
        Err(_) => return false,
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let path = line.trim().replace('/', "\\").to_lowercase();
        if !path.is_empty() && path.starts_with(&runtime_dir) && path.ends_with("javaw.exe") {
            return true;
        }
    }
    false
}

/// Fresh probe used before launching the game.
pub fn is_mc_running_fresh() -> bool {
    detect_running_mc_client()
}

/// Cached probe (3 seconds) used by periodic status polling.
pub fn is_mc_running_cached(shared: &Arc<ServerShared>) -> bool {
    {
        let guard = shared.game_probe.lock().unwrap();
        if let Some((at, running)) = *guard {
            if at.elapsed() < Duration::from_secs(3) {
                return running;
            }
        }
    }
    let running = detect_running_mc_client();
    *shared.game_probe.lock().unwrap() = Some((Instant::now(), running));
    running
}

// ---------------------------------------------------------------------------
// LAN world detection from Minecraft's latest.log
// ---------------------------------------------------------------------------

/// Log lines Minecraft writes when a singleplayer world is opened to LAN:
///   1.20.1 / 1.21.x: "Started serving on 54321"
///   26.x (new versioning): "Published LAN server on port 54321"
/// Older builds: "Local game hosted on port 54321"
/// The port is always right after the pattern.
const LAN_PUBLISH_PATTERNS: &[&str] = &[
    "Started serving on ",
    "Published LAN server on port ",
    "hosted on port ",
    "serving on port ",
];

/// Log fragments that mean the LAN world was closed after publishing.
const LAN_STOP_PATTERNS: &[&str] = &[
    "stopping server",
    "stopping singleplayer server",
    "unpublishing integrated server",
];

fn detect_lan_port_from_text(text: &str) -> Option<u16> {
    let mut last: Option<(usize, u16)> = None;
    for pat in LAN_PUBLISH_PATTERNS {
        let mut start = 0usize;
        while let Some(pos) = text[start..].find(pat) {
            let abs = start + pos;
            let after = &text[abs + pat.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(p) = digits.parse::<u16>() {
                if p >= 1024 && last.map(|(i, _)| abs > i).unwrap_or(true) {
                    last = Some((abs, p));
                }
            }
            start = abs + pat.len();
        }
    }
    let (idx, port) = last?;
    let tail = text[idx..].to_lowercase();
    if LAN_STOP_PATTERNS.iter().any(|s| tail.contains(s)) {
        return None;
    }
    Some(port)
}

fn detect_lan_port() -> Option<u16> {
    let path = appdata_dir().ok()?.join(".minecraft").join("logs").join("latest.log");
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let from = len.saturating_sub(400_000);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    detect_lan_port_from_text(&text)
}

// ---------------------------------------------------------------------------
// Combined online status
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
pub struct OnlineStatus {
    pub radmin_ip: Option<String>,
    pub local_ip: Option<String>,
    pub hostname: String,
    pub adapters: Vec<AdapterInfo>,
    pub game_running: bool,
    pub lan_active: bool,
    pub lan_port: Option<u16>,
    pub lan_address: Option<String>,
    pub server: ServerRuntime,
    pub server_address: Option<String>,
    pub server_local_address: Option<String>,
}

#[tauri::command]
pub fn get_online_status(state: State<'_, AppState>, force: Option<bool>) -> OnlineStatus {
    if force == Some(true) {
        *state.server.net_cache.lock().unwrap() = None;
        *state.server.game_probe.lock().unwrap() = None;
    }
    let net = cached_network(&state.server);
    let atomic_running = state
        .game_running
        .load(std::sync::atomic::Ordering::SeqCst);
    // Also detect a game launched before the launcher was reopened.
    let game_running = atomic_running || is_mc_running_cached(&state.server);
    let lan_port = if game_running { detect_lan_port() } else { None };
    let lan_address = lan_port.and_then(|p| {
        net.radmin_ip
            .clone()
            .or_else(|| net.local_ip.clone())
            .map(|ip| format!("{}:{}", ip, p))
    });
    let server = state.server.runtime.lock().unwrap().clone();
    let server_address = if server.port > 0 {
        net.radmin_ip
            .clone()
            .or_else(|| net.local_ip.clone())
            .map(|ip| format!("{}:{}", ip, server.port))
    } else {
        None
    };
    let server_local_address = if server.port > 0 {
        Some(format!("127.0.0.1:{}", server.port))
    } else {
        None
    };
    OnlineStatus {
        radmin_ip: net.radmin_ip,
        local_ip: net.local_ip,
        hostname: net.hostname,
        adapters: net.adapters,
        game_running,
        lan_active: lan_port.is_some(),
        lan_port,
        lan_address,
        server,
        server_address,
        server_local_address,
    }
}

// ---------------------------------------------------------------------------
// Firewall rules (UAC elevation once)
// ---------------------------------------------------------------------------

fn collect_executables(root: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 8 {
        return;
    }
    let Ok(rd) = fs::read_dir(root) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_executables(&p, out, depth + 1);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.eq_ignore_ascii_case("javaw.exe") || name.eq_ignore_ascii_case("java.exe") {
                out.push(p);
            }
        }
    }
}

#[tauri::command]
pub fn allow_firewall(port: u16) -> Result<String, String> {
    let base = appdata_dir()?.join("MinoLauncher");
    let runtime = base.join("runtime");
    let mut exes: Vec<PathBuf> = Vec::new();
    collect_executables(&runtime, &mut exes, 0);
    exes.sort();
    exes.dedup();
    if exes.is_empty() {
        return Err(
            "Не найден Java лаунчера. Запустите Minecraft один раз, чтобы лаунчер скачал Java, и повторите."
                .to_string(),
        );
    }

    let port = if port == 0 { 25565 } else { port };
    let script_path = base.join("firewall_allow.ps1");
    let err_path = base.join("firewall_allow_error.txt");
    let _ = fs::remove_file(&err_path);
    let err_escaped = err_path.to_string_lossy().replace('\'', "''");
    // UTF-8 BOM so Windows PowerShell 5.1 reads Cyrillic paths correctly.
    let mut script = String::from("\u{FEFF}");
    script.push_str(
        "$ErrorActionPreference = 'Stop'\r\ntry {\r\nGet-NetFirewallRule -DisplayName 'Mino Minecraft Online*' -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue\r\n",
    );
    for exe in &exes {
        let p = exe.to_string_lossy().replace('\'', "''");
        script.push_str(&format!(
            "New-NetFirewallRule -DisplayName 'Mino Minecraft Online (Java)' -Direction Inbound -Program '{}' -Action Allow -Profile Any -Enabled True | Out-Null\r\n",
            p
        ));
    }
    let mut ports: HashSet<u16> = HashSet::new();
    ports.insert(port);
    ports.insert(25565);
    let port_list = ports
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    script.push_str(&format!(
        "New-NetFirewallRule -DisplayName 'Mino Minecraft Online (TCP {0})' -Direction Inbound -Protocol TCP -LocalPort {0} -Action Allow -Profile Any -Enabled True | Out-Null\r\n",
        port_list
    ));
    script.push_str(&format!(
        "}} catch {{\r\n  ($_ | Out-String) | Set-Content -Path '{}' -Encoding UTF8\r\n  exit 1\r\n}}\r\n",
        err_escaped
    ));
    fs::write(&script_path, script).map_err(|e| e.to_string())?;

    let sp = script_path.to_string_lossy().replace('\'', "''");
    // -PassThru + exit $p.ExitCode propagates the elevated script's result and
    // "$ErrorActionPreference='Stop'" makes a declined UAC prompt fail loudly.
    let command = format!(
        "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','{}' -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode }} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}",
        sp
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &command])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        let detail = fs::read_to_string(&err_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| String::from_utf8_lossy(&output.stderr).trim().to_string());
        return Err(if detail.is_empty() {
            "Не удалось добавить правила брандмауэра (вероятно, отклонён запрос UAC).".to_string()
        } else {
            format!("Не удалось добавить правила брандмауэра: {}", detail)
        });
    }
    let _ = fs::remove_file(&err_path);
    Ok(format!(
        "Брандмауэр: открыт входящий доступ для Java ({} правил) и TCP-портов {}",
        exes.len(),
        port_list
    ))
}

// ---------------------------------------------------------------------------
// Minecraft servers.dat (NBT) — add friend server to the in-game list
// ---------------------------------------------------------------------------

fn nbt_put_str(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    let len = b.len().min(65535) as u16;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&b[..len as usize]);
}

fn build_servers_dat(entries: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(10);
    nbt_put_str(&mut out, "");
    out.push(9);
    nbt_put_str(&mut out, "servers");
    out.push(10);
    out.extend_from_slice(&(entries.len() as i32).to_be_bytes());
    for (name, ip) in entries {
        out.push(8);
        nbt_put_str(&mut out, "ip");
        nbt_put_str(&mut out, ip);
        out.push(8);
        nbt_put_str(&mut out, "name");
        nbt_put_str(&mut out, name);
        out.push(1);
        nbt_put_str(&mut out, "acceptTextures");
        out.push(0);
        out.push(0);
    }
    out.push(0);
    out
}

struct NbtCursor<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> NbtCursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ()> {
        if self.i + n > self.b.len() {
            return Err(());
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ()> {
        Ok(self.take(1)?[0])
    }
    fn i16(&mut self) -> Result<i16, ()> {
        let s = self.take(2)?;
        Ok(i16::from_be_bytes([s[0], s[1]]))
    }
    fn i32(&mut self) -> Result<i32, ()> {
        let s = self.take(4)?;
        Ok(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn string(&mut self) -> Result<String, ()> {
        let len = self.i16()? as u16 as usize;
        let s = self.take(len)?;
        Ok(String::from_utf8_lossy(s).to_string())
    }
    fn skip_payload(&mut self, tag: u8) -> Result<(), ()> {
        match tag {
            1 => {
                self.take(1)?;
            }
            2 => {
                self.take(2)?;
            }
            3 => {
                self.take(4)?;
            }
            4 => {
                self.take(8)?;
            }
            5 => {
                self.take(4)?;
            }
            6 => {
                self.take(8)?;
            }
            7 => {
                let n = self.i32()?;
                self.take(n.max(0) as usize)?;
            }
            8 => {
                self.string()?;
            }
            9 => {
                let elem = self.u8()?;
                let len = self.i32()?;
                for _ in 0..len.max(0) {
                    self.skip_payload(elem)?;
                }
            }
            10 => loop {
                let t = self.u8()?;
                if t == 0 {
                    break;
                }
                self.string()?;
                self.skip_payload(t)?;
            },
            11 => {
                let n = self.i32()?;
                self.take(n.max(0) as usize * 4)?;
            }
            12 => {
                let n = self.i32()?;
                self.take(n.max(0) as usize * 8)?;
            }
            _ => return Err(()),
        }
        Ok(())
    }
}

fn parse_servers_dat(bytes: &[u8]) -> Option<Vec<(String, String)>> {
    let mut c = NbtCursor { b: bytes, i: 0 };
    if c.u8().ok()? != 10 {
        return None;
    }
    c.string().ok()?;
    let mut entries = Vec::new();
    loop {
        let t = c.u8().ok()?;
        if t == 0 {
            break;
        }
        let name = c.string().ok()?;
        if t == 9 && name == "servers" {
            let elem = c.u8().ok()?;
            if elem != 10 {
                return None;
            }
            let len = c.i32().ok()?;
            for _ in 0..len.max(0) {
                let mut ip = String::new();
                let mut nm = String::new();
                loop {
                    let ft = c.u8().ok()?;
                    if ft == 0 {
                        break;
                    }
                    let fname = c.string().ok()?;
                    if ft == 8 && fname == "ip" {
                        ip = c.string().ok()?;
                    } else if ft == 8 && fname == "name" {
                        nm = c.string().ok()?;
                    } else {
                        c.skip_payload(ft).ok()?;
                    }
                }
                if !ip.is_empty() {
                    entries.push((nm, ip));
                }
            }
        } else {
            c.skip_payload(t).ok()?;
        }
    }
    Some(entries)
}

fn normalize_address(raw: &str) -> Result<String, String> {
    let addr = raw.trim();
    if addr.is_empty() {
        return Err("Введите адрес сервера (например, 26.x.x.x:25565)".to_string());
    }
    if addr.chars().any(|c| c.is_whitespace()) {
        return Err("Адрес сервера не должен содержать пробелы".to_string());
    }
    let addr = if addr.contains(':') {
        addr.to_string()
    } else {
        format!("{}:25565", addr)
    };
    let (host, port) = addr.rsplit_once(':').ok_or("Неверный адрес сервера")?;
    if host.is_empty() {
        return Err("Не указан IP или домен сервера".to_string());
    }
    let port_num: u16 = port.parse().map_err(|_| "Неверный порт сервера".to_string())?;
    if port_num == 0 {
        return Err("Неверный порт сервера".to_string());
    }
    Ok(format!("{}:{}", host, port_num))
}

#[tauri::command]
pub fn add_server_to_mc(name: String, address: String) -> Result<String, String> {
    let addr = normalize_address(&address)?;
    let name = {
        let n = name.trim();
        if n.is_empty() {
            "Mino Server".to_string()
        } else {
            n.chars().take(48).collect()
        }
    };
    let mc_dir = appdata_dir()?.join(".minecraft");
    fs::create_dir_all(&mc_dir).map_err(|e| e.to_string())?;
    let path = mc_dir.join("servers.dat");

    let mut entries: Vec<(String, String)> = Vec::new();
    if path.exists() {
        let _ = fs::copy(&path, mc_dir.join("servers.dat.mino-backup"));
        if let Ok(bytes) = fs::read(&path) {
            if let Some(parsed) = parse_servers_dat(&bytes) {
                entries = parsed;
            }
        }
    }
    entries.retain(|(_, ip)| !ip.eq_ignore_ascii_case(&addr));
    entries.insert(0, (name.clone(), addr.clone()));

    let data = build_servers_dat(&entries);
    let tmp = mc_dir.join("servers.dat.mino-tmp");
    fs::write(&tmp, &data).map_err(|e| e.to_string())?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    Ok(addr)
}

// ---------------------------------------------------------------------------
// Tests for pure helpers
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_radmin_from_ipconfig() {
        let sample = "\r\nWindows IP Configuration\r\n\r\nEthernet adapter Radmin VPN:\r\n\r\n   IPv4 Address. . . . . . . . . . . : 26.230.197.61\r\n   Subnet Mask . . . . . . . . . . . : 255.0.0.0\r\n\r\nEthernet adapter Ethernet:\r\n\r\n   IPv4 Address. . . . . . . . . . . : 192.168.1.190\r\n";
        let adapters = parse_ipconfig(sample);
        assert_eq!(adapters.len(), 2);
        assert_eq!(adapters[0].ipv4, vec!["26.230.197.61"]);
        assert_eq!(adapters[1].ipv4, vec!["192.168.1.190"]);
    }

    #[test]
    fn detects_lan_port_and_stop() {
        // 1.20.1 / 1.21.x wording.
        let log = "[12:00:00] [Render thread/INFO]: Started serving on 54321\n";
        assert_eq!(detect_lan_port_from_text(log), Some(54321));
        let closed = format!(
            "{}[12:01:00] [Server thread/INFO]: Stopping server\n",
            log
        );
        assert_eq!(detect_lan_port_from_text(&closed), None);
        // 26.x wording.
        let log26 = "[12:00:00] [Render thread/INFO]: Published LAN server on port 51234\n";
        assert_eq!(detect_lan_port_from_text(log26), Some(51234));
        let closed26 = format!(
            "{}[12:01:00] [Render thread/INFO]: Unpublishing integrated server (was on port 51234)\n",
            log26
        );
        assert_eq!(detect_lan_port_from_text(&closed26), None);
        // Re-opening a world after closing works (latest publish wins).
        let reopened = format!("{}[12:02:00] [Render thread/INFO]: Started serving on 55000\n", closed);
        assert_eq!(detect_lan_port_from_text(&reopened), Some(55000));
        // Legacy wording.
        let legacy = "[12:00:00] [Render thread/INFO]: Local game hosted on port 54321\n";
        assert_eq!(detect_lan_port_from_text(legacy), Some(54321));
        // No publish line at all.
        assert_eq!(detect_lan_port_from_text("[12:00:00] [Render thread/INFO]: Hello\n"), None);
    }

    #[test]
    fn servers_dat_roundtrip() {
        let entries = vec![
            ("Друг".to_string(), "26.1.2.3:25565".to_string()),
            ("Test".to_string(), "192.168.1.5:25565".to_string()),
        ];
        let bytes = build_servers_dat(&entries);
        let parsed = parse_servers_dat(&bytes).unwrap();
        assert_eq!(parsed, entries);
    }

    #[test]
    fn lan_offline_mod_is_installed_only_for_forge_1201() {
        let dir = std::env::temp_dir().join("mino-lan-mod-test");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        ensure_lan_offline_mod(&dir, "1.20.1-forge-47.4.32");
        let path = dir.join("mods").join(LAN_OFFLINE_MOD_FILENAME);
        assert_eq!(fs::read(&path).unwrap(), LAN_OFFLINE_MOD_BYTES);
        let mut other = dir.clone();
        other.push("other");
        let _ = fs::create_dir_all(other.join("mods"));
        ensure_lan_offline_mod(&other, "1.21.1-forge-52.0.0");
        assert!(!other.join("mods").join(LAN_OFFLINE_MOD_FILENAME).exists());
        ensure_lan_offline_mod(&dir, "fabric-1.20.1");
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn properties_are_merged() {
        let dir = std::env::temp_dir().join("mino-online-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("server.properties");
        let _ = fs::write(&path, "motd=Old\nserver-port=25565\nview-distance=10\n");
        update_server_properties(
            &path,
            &[
                ("online-mode", "false".to_string()),
                ("server-port", "25570".to_string()),
                ("motd", "Привет".to_string()),
            ],
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("online-mode=false"));
        assert!(text.contains("server-port=25570"));
        assert!(text.contains("motd=\\u041F\\u0440\\u0438\\u0432\\u0435\\u0442"));
        assert!(text.contains("view-distance=10"));
        let _ = fs::remove_dir_all(&dir);
    }
}
