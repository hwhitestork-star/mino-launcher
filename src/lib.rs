mod catalog;
mod mc_runner;
mod online;
mod skins;
pub mod updater;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{Emitter, State};
use tokio::io::AsyncWriteExt;

const USER_AGENT: &str = "MinoLauncher/1.0.0 (hevik)";

pub struct AppState {
    pub game_running: Arc<AtomicBool>,
    pub server: Arc<online::ServerShared>,
    pub updater: Arc<updater::UpdateShared>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct LauncherProfile {
    pub username: String,
    #[serde(default)]
    pub custom_uuid: Option<String>,
    pub selected_version: String,
    pub account_type: String,
    pub skin_name: String,
    pub ram_mb: u32,
    pub fullscreen: bool,
    pub close_on_launch: bool,
    pub jvm_args: String,
    pub onboarding_done: bool,
}

impl Default for LauncherProfile {
    fn default() -> Self {
        Self {
            username: "Hevik".to_string(),
            custom_uuid: None,
            selected_version: "1.21.4".to_string(),
            account_type: "offline".to_string(),
            skin_name: "Hevik".to_string(),
            ram_mb: 4096,
            fullscreen: false,
            close_on_launch: false,
            jvm_args: "-XX:+UseG1GC".to_string(),
            onboarding_done: false,
        }
    }
}

#[derive(Serialize)]
pub struct LoadProfileResponse {
    pub exists: bool,
    pub profile: LauncherProfile,
    pub path: String,
}

#[derive(Serialize, Deserialize)]
struct MojangManifest {
    latest: MojangLatest,
    versions: Vec<MojangVersionRaw>,
}

#[derive(Serialize, Deserialize)]
struct MojangLatest {
    release: String,
    snapshot: String,
}

#[derive(Serialize, Deserialize)]
struct MojangVersionRaw {
    id: String,
    #[serde(rename = "type")]
    vtype: String,
    #[serde(rename = "releaseTime")]
    release_time: String,
}

#[derive(Serialize)]
pub struct McVersionItem {
    pub id: String,
    pub vtype: String,
    pub badge: String,
    pub desc: String,
}

#[derive(Serialize)]
pub struct VersionsResponse {
    pub latest_release: String,
    pub versions: Vec<McVersionItem>,
}

#[derive(Serialize, Deserialize)]
struct ModrinthSearchRaw {
    hits: Vec<ModrinthHitRaw>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ModrinthHitRaw {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub author: String,
    pub latest_version: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ModrinthVersionRaw {
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    files: Vec<ModrinthFileRaw>,
}

#[derive(Serialize, Deserialize)]
struct ModrinthFileRaw {
    url: String,
    filename: String,
    primary: bool,
}

#[derive(Serialize, Clone)]
pub struct DownloadProgressPayload {
    pub label: String,
    pub percent: u8,
    pub downloaded_mb: f64,
    pub total_mb: f64,
    pub done: bool,
}

#[derive(Serialize)]
pub struct LocalFileItem {
    pub name: String,
    pub size_kb: u64,
    pub path: String,
}

fn appdata_dir() -> Result<PathBuf, String> {
    std::env::var("APPDATA")
        .or_else(|_| std::env::var("LOCALAPPDATA"))
        .map(PathBuf::from)
        .map_err(|e| e.to_string())
}

fn profile_file_path() -> Result<PathBuf, String> {
    Ok(appdata_dir()?.join("MinoLauncher").join("profile.json"))
}

fn content_dir(content_type: &str) -> Result<PathBuf, String> {
    let base = appdata_dir()?;
    let dir = match content_type {
        "mod" | "mods" => base.join(".minecraft").join("mods"),
        "resourcepack" | "resourcepacks" => base.join(".minecraft").join("resourcepacks"),
        "shader" | "shaders" => base.join(".minecraft").join("shaderpacks"),
        "modpack" | "modpacks" => base.join("MinoLauncher").join("modpacks"),
        "skin" | "skins" => base.join("MinoLauncher").join("skins"),
        _ => base.join("MinoLauncher").join("downloads"),
    };
    if !dir.exists() {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn load_profile() -> Result<LoadProfileResponse, String> {
    let path = profile_file_path()?;
    if path.exists() {
        let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let profile: LauncherProfile = serde_json::from_str(&raw).unwrap_or_default();
        Ok(LoadProfileResponse {
            exists: true,
            profile,
            path: path.to_string_lossy().to_string(),
        })
    } else {
        Ok(LoadProfileResponse {
            exists: false,
            profile: LauncherProfile::default(),
            path: path.to_string_lossy().to_string(),
        })
    }
}

#[tauri::command]
fn save_profile(profile: LauncherProfile) -> Result<String, String> {
    let path = profile_file_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&profile).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn fetch_minecraft_versions() -> Result<VersionsResponse, String> {
    let client = http_client()?;
    let manifest: MojangManifest = client
        .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let mut versions = Vec::with_capacity(manifest.versions.len());

    for v in manifest.versions {
        let (badge, desc) = match v.vtype.as_str() {
            "release" => ("Релиз".to_string(), format!("Официальный релиз ({})", &v.release_time[..10])),
            "snapshot" => ("Снапшот".to_string(), format!("Тестовая сборка ({})", &v.release_time[..10])),
            _ => ("Старая".to_string(), format!("Архивная версия ({})", &v.release_time[..10])),
        };
        versions.push(McVersionItem {
            id: v.id,
            vtype: v.vtype,
            badge,
            desc,
        });
    }

    Ok(VersionsResponse {
        latest_release: manifest.latest.release,
        versions,
    })
}

#[tauri::command]
fn list_installed_versions() -> Result<Vec<String>, String> {
    let versions_dir = appdata_dir()?.join(".minecraft").join("versions");
    if !versions_dir.exists() {
        return Ok(Vec::new());
    }
    let mut installed = Vec::new();
    for entry in fs::read_dir(&versions_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            let jar = path.join(format!("{}.jar", name));
            let json = path.join(format!("{}.json", name));
            let has_loader = name.starts_with("fabric-")
                || name.contains("-forge-")
                || name.contains("-neoforge-");
            if json.exists() && (jar.exists() || has_loader) {
                installed.push(name);
            }
        }
    }
    Ok(installed)
}

#[tauri::command]
fn delete_installed_version(version_id: String) -> Result<(), String> {
    let target = appdata_dir()?.join(".minecraft").join("versions").join(&version_id);
    if target.exists() && target.is_dir() {
        fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn search_modrinth(
    project_type: String,
    query: String,
    game_version: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<ModrinthHitRaw>, String> {
    let client = http_client()?;
    let lim = limit.unwrap_or(18).to_string();
    let clean_gv = game_version
        .as_deref()
        .map(|s| s.strip_prefix("fabric-").unwrap_or(s));
    let facets = match clean_gv {
        Some(gv) if !gv.is_empty() => {
            format!("[[\"project_type:{}\"],[\"versions:{}\"]]", project_type, gv)
        }
        _ => format!("[[\"project_type:{}\"]]", project_type),
    };

    let res: ModrinthSearchRaw = client
        .get("https://api.modrinth.com/v2/search")
        .query(&[
            ("query", query.as_str()),
            ("facets", facets.as_str()),
            ("limit", lim.as_str()),
            ("index", "downloads"),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    Ok(res.hits)
}

#[tauri::command]
async fn download_modrinth_project(
    app: tauri::AppHandle,
    project_id: String,
    project_type: String,
    title: String,
    game_version: Option<String>,
) -> Result<LocalFileItem, String> {
    let client = http_client()?;
    let versions_url = format!("https://api.modrinth.com/v2/project/{}/version", project_id);
    let clean_gv = game_version
        .as_deref()
        .map(|s| s.strip_prefix("fabric-").unwrap_or(s));

    let mut req = client.get(&versions_url);
    let mut query_params: Vec<(&str, String)> = Vec::new();
    if let Some(gv) = clean_gv {
        if !gv.is_empty() {
            query_params.push(("game_versions", format!("[\"{}\"]", gv)));
        }
    }
    if project_type == "mod" {
        query_params.push(("loaders", "[\"fabric\"]".to_string()));
    }
    if !query_params.is_empty() {
        req = req.query(&query_params);
    }

    let mut versions: Vec<ModrinthVersionRaw> = req
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    if versions.is_empty() {
        versions = client
            .get(&versions_url)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
    }

    let target_ver = match clean_gv {
        Some(gv) if !gv.is_empty() => versions
            .iter()
            .find(|v| {
                v.game_versions.iter().any(|g| g == gv)
                    && (project_type != "mod" || v.loaders.iter().any(|l| l == "fabric"))
            })
            .or_else(|| versions.iter().find(|v| v.game_versions.iter().any(|g| g == gv)))
            .or_else(|| versions.first()),
        _ => versions.first(),
    }
    .ok_or("У проекта нет доступных файлов для этой версии и загрузчика Fabric")?;

    let file = target_ver
        .files
        .iter()
        .find(|f| f.primary)
        .or_else(|| target_ver.files.first())
        .ok_or("Файл не найден")?;

    let dest_dir = content_dir(&project_type)?;
    // Remove older jar of the same mod prefix (e.g. iris-neoforge / older sodium) to prevent mixin conflicts
    if project_type == "mod" {
        let lower_new = file.filename.to_lowercase();
        let prefix = lower_new.split('-').next().unwrap_or("");
        if prefix.len() >= 3 {
            if let Ok(entries) = fs::read_dir(&dest_dir) {
                for e in entries.flatten() {
                    let existing = e.file_name().to_string_lossy().to_lowercase();
                    if existing.ends_with(".jar") && existing.starts_with(prefix) && existing != lower_new {
                        let _ = fs::remove_file(e.path());
                    }
                }
            }
        }
    }
    let dest_path = dest_dir.join(&file.filename);

    let resp = client.get(&file.url).send().await.map_err(|e| e.to_string())?;
    let total_bytes = resp.content_length().unwrap_or(0);
    let total_mb = (total_bytes as f64) / (1024.0 * 1024.0);

    let mut out = tokio::fs::File::create(&dest_path)
        .await
        .map_err(|e| e.to_string())?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        out.write_all(&bytes).await.map_err(|e| e.to_string())?;
        downloaded += bytes.len() as u64;

        let percent = if total_bytes > 0 {
            ((downloaded as f64 / total_bytes as f64) * 100.0).min(99.0) as u8
        } else {
            50
        };
        let _ = app.emit(
            "download-progress",
            DownloadProgressPayload {
                label: format!("Загрузка: {}", file.filename),
                percent,
                downloaded_mb: downloaded as f64 / (1024.0 * 1024.0),
                total_mb,
                done: false,
            },
        );
    }

    out.flush().await.map_err(|e| e.to_string())?;
    let _ = app.emit(
        "download-progress",
        DownloadProgressPayload {
            label: format!("Установлено: {}", title),
            percent: 100,
            downloaded_mb: downloaded as f64 / (1024.0 * 1024.0),
            total_mb: downloaded as f64 / (1024.0 * 1024.0),
            done: true,
        },
    );

    Ok(LocalFileItem {
        name: file.filename.clone(),
        size_kb: (downloaded / 1024).max(1),
        path: dest_path.to_string_lossy().to_string(),
    })
}

#[tauri::command]
fn list_local_content(content_type: String) -> Result<Vec<LocalFileItem>, String> {
    let dir = content_dir(&content_type)?;
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_file() {
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            items.push(LocalFileItem {
                name: entry.file_name().to_string_lossy().to_string(),
                size_kb: (meta.len() / 1024).max(1),
                path: path.to_string_lossy().to_string(),
            });
        }
    }
    Ok(items)
}

#[tauri::command]
async fn import_local_file(content_type: String) -> Result<Option<LocalFileItem>, String> {
    let (title, exts): (&str, &[&str]) = match content_type.as_str() {
        "mod" | "mods" => ("Выбери файл мода (.jar)", &["jar"]),
        "modpack" | "modpacks" => ("Выбери модпак (.mrpack, .zip)", &["mrpack", "zip"]),
        "resourcepack" | "resourcepacks" => ("Выбери ресурс-пак (.zip)", &["zip"]),
        "shader" | "shaders" => ("Выбери шейдер (.zip)", &["zip"]),
        "skin" | "skins" => ("Выбери скин (.png)", &["png"]),
        _ => ("Выбери файл", &["zip", "jar"]),
    };

    let picked = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("Файлы", exts)
        .pick_file()
        .await;

    let Some(file) = picked else {
        return Ok(None);
    };

    let src_path = file.path().to_path_buf();
    let file_name = src_path
        .file_name()
        .ok_or("Некорректное имя файла")?
        .to_string_lossy()
        .to_string();

    let dest_dir = content_dir(&content_type)?;
    let dest_path = dest_dir.join(&file_name);
    fs::copy(&src_path, &dest_path).map_err(|e| e.to_string())?;
    let size_kb = (fs::metadata(&dest_path).map(|m| m.len()).unwrap_or(0) / 1024).max(1);

    Ok(Some(LocalFileItem {
        name: file_name,
        size_kb,
        path: dest_path.to_string_lossy().to_string(),
    }))
}

#[tauri::command]
fn delete_local_file(content_type: String, filename: String) -> Result<(), String> {
    let dir = content_dir(&content_type)?;
    let target = dir.join(&filename);
    if target.exists() && target.is_file() {
        fs::remove_file(target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Serialize)]
pub struct LegacyAccountInfo {
    pub username: String,
    pub uuid: String,
    pub source: String,
}

#[derive(Deserialize)]
struct LegacyProfilesJson {
    #[serde(rename = "userSet")]
    user_set: Option<LegacyUserSet>,
}

#[derive(Deserialize)]
struct LegacyUserSet {
    selected: Option<LegacySelected>,
    list: Option<Vec<LegacyUserEntry>>,
}

#[derive(Deserialize)]
struct LegacySelected {
    username: Option<String>,
}

#[derive(Deserialize)]
struct LegacyUserEntry {
    username: String,
    uuid: Option<String>,
}

#[tauri::command]
fn import_legacy_account() -> Result<LegacyAccountInfo, String> {
    let base = appdata_dir()?;
    let candidates = [
        base.join(".tlauncher")
            .join("legacy")
            .join("Minecraft")
            .join("game")
            .join("tlauncher_profiles.json"),
        base.join(".minecraft").join("TlauncherProfiles.json"),
    ];

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if let Ok(parsed) = serde_json::from_str::<LegacyProfilesJson>(&raw) {
            if let Some(uset) = parsed.user_set {
                let selected_name = uset.selected.and_then(|s| s.username);
                if let Some(list) = uset.list {
                    let entry = selected_name
                        .as_deref()
                        .and_then(|sn| list.iter().find(|u| u.username == sn))
                        .or_else(|| list.first());
                    if let Some(acc) = entry {
                        return Ok(LegacyAccountInfo {
                            username: acc.username.clone(),
                            uuid: acc.uuid.clone().unwrap_or_default(),
                            source: "Legacy Launcher".to_string(),
                        });
                    }
                }
            }
        }
    }

    Err("Аккаунт Legacy Launcher не найден на этом ПК".to_string())
}

#[derive(Deserialize)]
struct FabricLoaderEntry {
    loader: FabricLoaderMeta,
}

#[derive(Deserialize)]
struct FabricLoaderMeta {
    version: String,
    stable: Option<bool>,
}

#[derive(Serialize)]
pub struct RequirementsStatus {
    pub base_version: String,
    pub fabric_supported: bool,
    pub fabric_installed: bool,
    pub has_fabric_api: bool,
    pub has_sodium: bool,
    pub has_iris: bool,
}

#[tauri::command]
async fn check_content_requirements(game_version: String) -> Result<RequirementsStatus, String> {
    let base_ver = game_version
        .strip_prefix("fabric-")
        .unwrap_or(&game_version)
        .to_string();

    let fabric_dir = appdata_dir()?
        .join(".minecraft")
        .join("versions")
        .join(format!("fabric-{}", base_ver));
    let fabric_installed = fabric_dir.join(format!("fabric-{}.json", base_ver)).exists();

    let mods_dir = appdata_dir()?.join(".minecraft").join("mods");
    let mut has_fabric_api = false;
    let mut has_sodium = false;
    let mut has_iris = false;

    if let Ok(entries) = fs::read_dir(&mods_dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.ends_with(".jar") {
                if name.contains("fabric-api") || name.contains("fabric_api") {
                    has_fabric_api = true;
                }
                if name.contains("sodium") {
                    has_sodium = true;
                }
                if name.contains("iris") {
                    has_iris = true;
                }
            }
        }
    }

    let client = http_client()?;
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{}", base_ver);
    let fabric_supported = match client.get(&url).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .json::<Vec<FabricLoaderEntry>>()
            .await
            .map(|v| !v.is_empty())
            .unwrap_or(false),
        _ => false,
    };

    Ok(RequirementsStatus {
        base_version: base_ver,
        fabric_supported,
        fabric_installed,
        has_fabric_api,
        has_sodium,
        has_iris,
    })
}

#[tauri::command]
async fn install_fabric_loader(game_version: String) -> Result<String, String> {
    let base_ver = game_version
        .strip_prefix("fabric-")
        .unwrap_or(&game_version)
        .to_string();

    let client = http_client()?;
    let list_url = format!("https://meta.fabricmc.net/v2/versions/loader/{}", base_ver);
    let loaders: Vec<FabricLoaderEntry> = client
        .get(&list_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let picked = loaders
        .iter()
        .find(|l| l.loader.stable.unwrap_or(false))
        .or_else(|| loaders.first())
        .ok_or_else(|| format!("Fabric ещё не вышел для версии {}", base_ver))?;

    let profile_url = format!(
        "https://meta.fabricmc.net/v2/versions/loader/{}/{}/profile/json",
        base_ver, picked.loader.version
    );
    let mut profile_json: serde_json::Value = client
        .get(&profile_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let fabric_id = format!("fabric-{}", base_ver);
    if let Some(obj) = profile_json.as_object_mut() {
        obj.insert("id".to_string(), serde_json::Value::String(fabric_id.clone()));
    }

    let ver_dir = appdata_dir()?
        .join(".minecraft")
        .join("versions")
        .join(&fabric_id);
    fs::create_dir_all(&ver_dir).map_err(|e| e.to_string())?;
    let json_path = ver_dir.join(format!("{}.json", fabric_id));
    let text = serde_json::to_string_pretty(&profile_json).map_err(|e| e.to_string())?;
    fs::write(&json_path, text).map_err(|e| e.to_string())?;

    Ok(fabric_id)
}

#[derive(Deserialize)]
struct ForgePromotions {
    #[serde(default)]
    promos: std::collections::HashMap<String, String>,
}

fn tail_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().skip(count - max_chars).collect()
    }
}

/// Fallback when the Forge promotions JSON has no entry for a Minecraft version:
/// scan Forge's own Maven metadata for the newest release of `<mc>-<forge>`.
async fn latest_forge_from_maven(client: &reqwest::Client, base: &str) -> Option<String> {
    let xml = client
        .get("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;
    let prefix = format!("{}-", base);
    let mut best: Option<(Vec<u64>, String)> = None;
    let mut rest = xml.as_str();
    while let Some(start) = rest.find("<version>") {
        let after = &rest[start + "<version>".len()..];
        let Some(end) = after.find("</version>") else {
            break;
        };
        let ver = after[..end].trim();
        if let Some(forge) = ver.strip_prefix(&prefix) {
            if !forge.is_empty() && !forge.contains('-') {
                let key: Vec<u64> = forge
                    .split('.')
                    .map(|p| p.parse::<u64>().unwrap_or(0))
                    .collect();
                let better = match &best {
                    None => true,
                    Some((bk, _)) => key > *bk,
                };
                if better {
                    best = Some((key, forge.to_string()));
                }
            }
        }
        rest = after;
    }
    best.map(|(_, v)| v)
}

async fn resolve_forge_version(
    client: &reqwest::Client,
    base_ver: &str,
) -> Result<String, String> {
    let mut picked: Option<String> = None;
    if let Ok(resp) = client
        .get("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json")
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(promos) = resp.json::<ForgePromotions>().await {
                picked = promos
                    .promos
                    .get(&format!("{}-recommended", base_ver))
                    .or_else(|| promos.promos.get(&format!("{}-latest", base_ver)))
                    .cloned();
            }
        }
    }
    if picked.is_none() {
        picked = latest_forge_from_maven(client, base_ver).await;
    }
    picked
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "Forge ещё не выпущен для версии Minecraft {}. Установить Forge на неё пока нельзя.",
                base_ver
            )
        })
}

#[tauri::command]
async fn install_forge_loader(
    app: tauri::AppHandle,
    game_version: String,
) -> Result<String, String> {
    let base_ver = game_version
        .trim()
        .strip_prefix("fabric-")
        .unwrap_or(game_version.trim())
        .to_string();
    if base_ver.is_empty() {
        return Err("Не указана версия Minecraft для установки Forge".to_string());
    }

    let client = http_client()?;
    let forge_ver = resolve_forge_version(&client, &base_ver).await?;
    let version_id = format!("{}-forge-{}", base_ver, forge_ver);

    let base_dir = appdata_dir()?.join("MinoLauncher");
    let mc_dir = appdata_dir()?.join(".minecraft");
    let versions_dir = mc_dir.join("versions");
    let installed_json = versions_dir
        .join(&version_id)
        .join(format!("{}.json", version_id));
    if installed_json.exists() {
        return Ok(version_id);
    }

    fs::create_dir_all(&mc_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&versions_dir).map_err(|e| e.to_string())?;

    // The official Forge installer refuses to run unless the target .minecraft
    // has a launcher_profiles.json, so create a minimal one when it is missing.
    let launcher_profiles = mc_dir.join("launcher_profiles.json");
    if !launcher_profiles.exists() {
        let default_profiles = serde_json::json!({
            "profiles": {},
            "settings": {
                "enableSnapshots": false,
                "enableAdvanced": false,
                "keepLauncherOpen": false,
                "showGameLog": false,
                "showMenu": false,
                "soundOn": false
            },
            "version": 3
        });
        fs::write(
            &launcher_profiles,
            serde_json::to_string_pretty(&default_profiles).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }

    // Use (and download if needed) the Java runtime required by this MC version.
    let java_exe =
        mc_runner::ensure_java_for_version(&app, &client, &base_dir, &mc_dir, &base_ver).await?;

    let installer_name = format!("forge-{}-{}-installer.jar", base_ver, forge_ver);
    let installer_url = format!(
        "https://maven.minecraftforge.net/net/minecraftforge/forge/{0}-{1}/{2}",
        base_ver, forge_ver, installer_name
    );
    let downloads_dir = base_dir.join("downloads");
    fs::create_dir_all(&downloads_dir).map_err(|e| e.to_string())?;
    let installer_path = downloads_dir.join(&installer_name);

    mc_runner::download_file_atomic(
        &app,
        &client,
        &installer_url,
        &installer_path,
        &format!("Скачивание установщика Forge {}...", forge_ver),
    )
    .await?;

    let _ = app.emit(
        "download-progress",
        DownloadProgressPayload {
            label: format!("Установка Forge {} для Minecraft {}...", forge_ver, base_ver),
            percent: 99,
            downloaded_mb: 0.0,
            total_mb: 0.0,
            done: false,
        },
    );

    let mut cmd = tokio::process::Command::new(&java_exe);
    cmd.arg("-jar")
        .arg(&installer_path)
        .arg("--installClient")
        .arg(&mc_dir)
        .current_dir(&mc_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = match tokio::time::timeout(std::time::Duration::from_secs(1200), cmd.output()).await
    {
        Err(_) => {
            let _ = fs::remove_file(&installer_path);
            return Err(format!(
                "Установка Forge {} заняла слишком много времени и была прервана",
                forge_ver
            ));
        }
        Ok(Err(e)) => {
            let _ = fs::remove_file(&installer_path);
            return Err(format!("Не удалось запустить установщик Forge: {}", e));
        }
        Ok(Ok(out)) => out,
    };
    let _ = fs::remove_file(&installer_path);

    if !installed_json.exists() {
        let mut log_text = String::from_utf8_lossy(&output.stdout).to_string();
        if !output.stderr.is_empty() {
            log_text.push('\n');
            log_text.push_str(&String::from_utf8_lossy(&output.stderr));
        }
        let reason = if output.status.success() {
            "установщик завершился, но файл версии Forge не появился".to_string()
        } else {
            format!("код выхода {:?}", output.status.code())
        };
        let tail = tail_chars(&log_text, 700);
        return Err(if tail.is_empty() {
            format!("Не удалось установить Forge {} ({})", forge_ver, reason)
        } else {
            format!(
                "Не удалось установить Forge {} ({}): {}",
                forge_ver, reason, tail
            )
        });
    }

    let _ = app.emit(
        "download-progress",
        DownloadProgressPayload {
            label: format!("Forge {} установлен", forge_ver),
            percent: 100,
            downloaded_mb: 0.0,
            total_mb: 0.0,
            done: true,
        },
    );
    Ok(version_id)
}

#[tauri::command]
fn get_game_running_status(state: State<'_, AppState>) -> bool {
    state.game_running.load(Ordering::SeqCst)
}

#[tauri::command]
async fn launch_minecraft(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    version_id: String,
    username: String,
    custom_uuid: Option<String>,
    ram_mb: u32,
    fullscreen: bool,
    jvm_args: String,
    server: Option<String>,
    network_opt: Option<bool>,
) -> Result<String, String> {
    if state.game_running.load(Ordering::SeqCst) || online::is_mc_running_fresh() {
        return Err("Игра уже запущена! Закрой текущее окно Minecraft перед новым запуском.".to_string());
    }
    let base_dir = appdata_dir()?.join("MinoLauncher");
    let mc_dir = appdata_dir()?.join(".minecraft");
    // Apply the selected launcher skin (CustomSkinLoader LocalSkin + auto-install mod).
    // Best effort: skin problems must never block launching Minecraft.
    if let Ok(client) = http_client() {
        skins::prepare_skin_for_launch(&client, &mc_dir, &username).await;
    }
    mc_runner::download_and_launch_minecraft(
        app,
        state.game_running.clone(),
        base_dir,
        mc_dir,
        version_id,
        username,
        custom_uuid,
        ram_mb,
        fullscreen,
        jvm_args,
        server,
        network_opt.unwrap_or(true),
    )
    .await
}

#[tauri::command]
fn open_minecraft_folder() -> Result<String, String> {
    let mc_path = appdata_dir()?.join(".minecraft");
    if !mc_path.exists() {
        fs::create_dir_all(&mc_path).map_err(|e| e.to_string())?;
    }
    Command::new("explorer")
        .arg(&mc_path)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(mc_path.to_string_lossy().to_string())
}

/// Create a desktop shortcut pointing at the currently running Mino.exe.
/// Works no matter where the exe was moved (Desktop, USB drive, any folder).
#[tauri::command]
fn create_desktop_shortcut() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_s = exe.to_string_lossy().replace('\'', "''");
    let work_s = exe
        .parent()
        .map(|p| p.to_string_lossy().replace('\'', "''"))
        .unwrap_or_default();
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; $desktop = [Environment]::GetFolderPath('Desktop'); $lnk = Join-Path $desktop 'Mino.lnk'; $sc = $ws.CreateShortcut($lnk); $sc.TargetPath = '{exe}'; $sc.WorkingDirectory = '{work}'; $sc.IconLocation = '{exe},0'; $sc.Description = 'Mino Minecraft Launcher'; $sc.Save(); Write-Output $lnk",
        exe = exe_s,
        work = work_s
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // When started by the updater helper (`--apply-update ...`), swap the
    // executable and relaunch without initialising the GUI.
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = updater::run_update_helper(&args) {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .manage(AppState {
            game_running: Arc::new(AtomicBool::new(false)),
            server: Arc::new(online::ServerShared::default()),
            updater: Arc::new(updater::UpdateShared::default()),
        })
        .invoke_handler(tauri::generate_handler![
            load_profile,
            save_profile,
            import_legacy_account,
            get_game_running_status,
            check_content_requirements,
            install_fabric_loader,
            install_forge_loader,
            fetch_minecraft_versions,
            list_installed_versions,
            delete_installed_version,
            search_modrinth,
            download_modrinth_project,
            catalog::search_projects,
            catalog::download_project,
            skins::search_skins,
            skins::resolve_skin_nick,
            skins::apply_skin,
            skins::apply_local_skin,
            skins::get_skin_state,
            list_local_content,
            import_local_file,
            delete_local_file,
            launch_minecraft,
            open_minecraft_folder,
            create_desktop_shortcut,
            open_external_url,
            online::get_online_status,
            online::start_local_server,
            online::stop_local_server,
            online::open_local_server_folder,
            online::allow_firewall,
            online::add_server_to_mc,
            updater::get_app_version,
            updater::check_for_update,
            updater::download_and_install_update
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
