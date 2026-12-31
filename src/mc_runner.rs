use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::Emitter;
use tokio::io::AsyncWriteExt;

const CREATE_NO_WINDOW: u32 = 0x08000000;
const USER_AGENT: &str = "MinoLauncher/1.0.0 (hevik)";

#[derive(Serialize, Clone)]
pub struct GameStatusEvent {
    pub running: bool,
    pub version: Option<String>,
    pub crash_reason: Option<String>,
}

#[derive(Serialize, Clone)]
struct ProgressEvent {
    label: String,
    percent: u8,
    downloaded_mb: f64,
    total_mb: f64,
    done: bool,
}

#[derive(Deserialize)]
struct ManifestV2 {
    versions: Vec<ManifestVersion>,
}

#[derive(Deserialize)]
struct ManifestVersion {
    id: String,
    url: String,
}

#[derive(Deserialize, Clone)]
struct VersionJson {
    id: String,
    #[serde(rename = "inheritsFrom")]
    inherits_from: Option<String>,
    #[serde(rename = "type")]
    vtype: Option<String>,
    #[serde(rename = "mainClass")]
    main_class: Option<String>,
    #[serde(rename = "minecraftArguments")]
    minecraft_arguments: Option<String>,
    arguments: Option<VersionArguments>,
    #[serde(rename = "javaVersion")]
    java_version: Option<JavaVersionInfo>,
    downloads: Option<VersionDownloads>,
    #[serde(rename = "assetIndex")]
    asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    libraries: Vec<LibraryEntry>,
}

#[derive(Deserialize, Clone)]
struct VersionArguments {
    game: Option<Vec<Value>>,
    jvm: Option<Vec<Value>>,
}

#[derive(Deserialize, Clone)]
struct JavaVersionInfo {
    #[serde(rename = "majorVersion")]
    major_version: u32,
}

#[derive(Deserialize, Clone)]
struct VersionDownloads {
    client: DownloadFile,
    #[serde(default)]
    server: Option<DownloadFile>,
}

#[derive(Deserialize, Clone)]
struct DownloadFile {
    url: String,
}

#[derive(Deserialize, Clone)]
struct AssetIndexRef {
    id: String,
    url: String,
}

#[derive(Deserialize, Clone)]
struct LibraryEntry {
    name: Option<String>,
    url: Option<String>,
    downloads: Option<LibraryDownloads>,
    rules: Option<Vec<RuleEntry>>,
    natives: Option<HashMap<String, String>>,
}

#[derive(Deserialize, Clone)]
struct LibraryDownloads {
    artifact: Option<LibraryArtifact>,
    classifiers: Option<HashMap<String, LibraryArtifact>>,
}

#[derive(Deserialize, Clone)]
struct LibraryArtifact {
    path: String,
    url: String,
}

#[derive(Deserialize, Clone)]
struct RuleEntry {
    action: String,
    os: Option<RuleOs>,
    features: Option<Value>,
}

#[derive(Deserialize, Clone)]
struct RuleOs {
    name: Option<String>,
    arch: Option<String>,
}

#[derive(Deserialize)]
struct AssetIndexJson {
    objects: HashMap<String, AssetObject>,
}

#[derive(Deserialize)]
struct AssetObject {
    hash: String,
}

fn emit_progress(app: &tauri::AppHandle, label: &str, percent: u8, dl_mb: f64, tot_mb: f64, done: bool) {
    let _ = app.emit(
        "download-progress",
        ProgressEvent {
            label: label.to_string(),
            percent,
            downloaded_mb: dl_mb,
            total_mb: tot_mb,
            done,
        },
    );
}

fn find_file_recursive(root: &Path, filename: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.file_name().and_then(|n| n.to_str()) == Some(filename) {
            return Some(path);
        } else if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, filename) {
                return Some(found);
            }
        }
    }
    None
}

pub(crate) async fn download_file_atomic(
    app: &tauri::AppHandle,
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    label: &str,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} для {}", resp.status(), url));
    }
    let total = resp.content_length().unwrap_or(0);
    let total_mb = total as f64 / (1024.0 * 1024.0);

    let tmp_path = dest.with_extension("tmp");
    let mut out = tokio::fs::File::create(&tmp_path).await.map_err(|e| e.to_string())?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        out.write_all(&bytes).await.map_err(|e| e.to_string())?;
        downloaded += bytes.len() as u64;
        let pct = if total > 0 {
            ((downloaded as f64 / total as f64) * 100.0).min(99.0) as u8
        } else {
            50
        };
        emit_progress(app, label, pct, downloaded as f64 / (1024.0 * 1024.0), total_mb, false);
    }
    out.flush().await.map_err(|e| e.to_string())?;
    drop(out);
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp_path, dest).map_err(|e| e.to_string())?;
    Ok(())
}

fn extract_zip(zip_path: &Path, dest_dir: &Path, skip_meta_inf: bool) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        if skip_meta_inf && rel_path.starts_with("META-INF") {
            continue;
        }
        let out_path = dest_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut outfile = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut outfile).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn is_native_library_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains(":natives-")
        || lower.ends_with("-natives-windows")
        || lower.ends_with("-natives-windows-x86")
        || lower.ends_with("-natives-windows-arm64")
}

/// Extract native binaries from a natives jar preserving the internal layout
/// (`windows/x64/org/lwjgl/lwjgl.dll`), which is what LWJGL 3.4+ expects inside
/// `java.library.path`. Older versions keep DLLs at the jar root, so both work.
fn extract_natives(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        if rel_path.starts_with("META-INF") {
            continue;
        }
        let file_name = match rel_path.file_name().and_then(|n| n.to_str()) {
            Some(f) => f.to_lowercase(),
            None => continue,
        };
        let is_native = file_name.ends_with(".dll")
            || file_name.ends_with(".so")
            || file_name.ends_with(".dylib")
            || file_name.ends_with(".jnilib");
        if !is_native {
            continue;
        }
        let out_path = dest_dir.join(&rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut outfile = fs::File::create(&out_path).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut outfile).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn library_allowed_on_windows(rules: &Option<Vec<RuleEntry>>) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    let mut allowed = false;
    for r in rules {
        if r.features.is_some() {
            continue;
        }
        let os_match = match &r.os {
            None => true,
            Some(os) => {
                let name_ok = os.name.as_deref().map_or(true, |n| n == "windows");
                let arch_ok = os.arch.as_deref().map_or(true, |a| {
                    #[cfg(target_arch = "x86_64")]
                    {
                        a == "x86_64" || a == "amd64"
                    }
                    #[cfg(target_arch = "aarch64")]
                    {
                        a == "arm64" || a == "aarch64"
                    }
                    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
                    {
                        a == "x86"
                    }
                });
                name_ok && arch_ok
            }
        };
        if os_match {
            allowed = r.action == "allow";
        }
    }
    allowed
}

/// Convert Maven coordinate `group:artifact:version[:classifier]` to `(dedup_key, relative_path)`
fn maven_to_path(coord: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = coord.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let key = if parts.len() >= 4 {
        format!("{}:{}:{}", parts[0], artifact, parts[3])
    } else {
        format!("{}:{}", parts[0], artifact)
    };
    let filename = if parts.len() >= 4 {
        format!("{}-{}-{}.jar", artifact, version, parts[3])
    } else {
        format!("{}-{}.jar", artifact, version)
    };
    let rel = format!("{}/{}/{}/{}", group_path, artifact, version, filename);
    Some((key, rel))
}

async fn ensure_java(
    app: &tauri::AppHandle,
    client: &reqwest::Client,
    base_dir: &Path,
    major: u32,
) -> Result<PathBuf, String> {
    let java_dir = base_dir.join("runtime").join(format!("java-{}", major));
    if let Some(javaw) = find_file_recursive(&java_dir, "javaw.exe") {
        return Ok(javaw);
    }

    fs::create_dir_all(&java_dir).map_err(|e| e.to_string())?;
    let zip_path = java_dir.join(format!("java-{}.zip", major));
    let jre_url = format!(
        "https://api.adoptium.net/v3/binary/latest/{}/ga/windows/x64/jre/hotspot/normal/eclipse",
        major
    );
    let jdk_url = format!(
        "https://api.adoptium.net/v3/binary/latest/{}/ga/windows/x64/jdk/hotspot/normal/eclipse",
        major
    );

    let dl_res = download_file_atomic(
        app,
        client,
        &jre_url,
        &zip_path,
        &format!("Скачивание Java {}...", major),
    )
    .await;

    if dl_res.is_err() {
        download_file_atomic(
            app,
            client,
            &jdk_url,
            &zip_path,
            &format!("Скачивание Java {} (JDK)...", major),
        )
        .await?;
    }

    emit_progress(app, &format!("Распаковка Java {}...", major), 95, 0.0, 0.0, false);
    let zp = zip_path.clone();
    let jd = java_dir.clone();
    tokio::task::spawn_blocking(move || extract_zip(&zp, &jd, false))
        .await
        .map_err(|e| e.to_string())??;
    let _ = fs::remove_file(&zip_path);

    find_file_recursive(&java_dir, "javaw.exe")
        .ok_or_else(|| format!("javaw.exe не найден для Java {}", major))
}

/// Ensure the Java runtime required by `version_id` (or its parent version) is
/// available and return the path to its `java.exe` (falls back to `javaw.exe`).
pub(crate) async fn ensure_java_for_version(
    app: &tauri::AppHandle,
    client: &reqwest::Client,
    base_dir: &Path,
    mc_dir: &Path,
    version_id: &str,
) -> Result<PathBuf, String> {
    let top = ensure_version_json(app, client, mc_dir, version_id).await?;
    let mut major = top.java_version.as_ref().map(|j| j.major_version);
    if major.is_none() {
        if let Some(parent_id) = &top.inherits_from {
            if let Ok(parent) = ensure_version_json(app, client, mc_dir, parent_id).await {
                major = parent.java_version.map(|j| j.major_version);
            }
        }
    }
    let major = major.unwrap_or(8);
    let javaw = ensure_java(app, client, base_dir, major).await?;
    let java = javaw.with_file_name("java.exe");
    Ok(if java.exists() { java } else { javaw })
}

fn offline_uuid(username: &str) -> String {
    let mut hash: [u8; 16] = [
        0x4d, 0x69, 0x6e, 0x6f, 0x4c, 0x61, 0x75, 0x6e, 0x63, 0x68, 0x65, 0x72, 0x31, 0x30, 0x30, 0x30,
    ];
    for (i, b) in username.as_bytes().iter().enumerate() {
        hash[i % 16] = hash[i % 16].wrapping_add(*b).rotate_left(3);
    }
    hash.iter().map(|b| format!("{:02x}", b)).collect()
}

fn replace_placeholders(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = arg.to_string();
    for (k, v) in vars {
        out = out.replace(k, v);
    }
    out
}

/// Resolve one entry of a version JSON `arguments` array (plain string or a
/// `{ "rules": [...], "value": ... }` object) for the current Windows host.
fn arg_values_for_windows(item: &Value) -> Vec<String> {
    if let Some(s) = item.as_str() {
        return vec![s.to_string()];
    }
    let Some(obj) = item.as_object() else {
        return Vec::new();
    };
    let rules: Option<Vec<RuleEntry>> = obj
        .get("rules")
        .and_then(|r| serde_json::from_value(r.clone()).ok());
    if !library_allowed_on_windows(&rules) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(value) = obj.get("value") {
        if let Some(s) = value.as_str() {
            out.push(s.to_string());
        } else if let Some(arr) = value.as_array() {
            for v in arr {
                if let Some(s) = v.as_str() {
                    out.push(s.to_string());
                }
            }
        }
    }
    out
}

/// Point all natives sub-paths (`${natives_directory}/java`, `.../lwjgl`, ...)
/// to the single flattened natives directory we extract DLLs into.
fn normalize_native_path(arg: &str, natives_str: &str) -> String {
    let mut out = arg.replace("${natives_directory}", natives_str);
    for sub in ["/java", "/lwjgl", "/jna", "/netty"] {
        let from = format!("{}{}", natives_str, sub);
        if out.contains(&from) {
            out = out.replace(&from, natives_str);
        }
    }
    out
}

/// Return the official Mojang server.jar download URL for a vanilla version.
pub(crate) async fn server_download_info(
    app: &tauri::AppHandle,
    client: &reqwest::Client,
    mc_dir: &Path,
    version_id: &str,
) -> Result<String, String> {
    let vj = ensure_version_json(app, client, mc_dir, version_id).await?;
    vj.downloads
        .and_then(|d| d.server)
        .map(|s| s.url)
        .ok_or_else(|| {
            format!(
                "Для версии {} нет официального сервера Mojang. Используйте режим «Открыть мир для сети».",
                version_id
            )
        })
}

async fn ensure_version_json(
    app: &tauri::AppHandle,
    client: &reqwest::Client,
    mc_dir: &Path,
    version_id: &str,
) -> Result<VersionJson, String> {
    let ver_dir = mc_dir.join("versions").join(version_id);
    fs::create_dir_all(&ver_dir).map_err(|e| e.to_string())?;
    let vjson_path = ver_dir.join(format!("{}.json", version_id));

    if !vjson_path.exists() {
        emit_progress(app, &format!("Поиск версии {} в Mojang...", version_id), 5, 0.0, 0.0, false);
        let manifest: ManifestV2 = client
            .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;

        let ver_ref = manifest
            .versions
            .into_iter()
            .find(|v| v.id == version_id)
            .ok_or_else(|| format!("Версия {} не найдена в базе Mojang", version_id))?;

        let text = client
            .get(&ver_ref.url)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())?;
        fs::write(&vjson_path, &text).map_err(|e| e.to_string())?;
    }

    let raw = fs::read_to_string(&vjson_path).map_err(|e| e.to_string())?;
    serde_json::from_str::<VersionJson>(&raw).map_err(|e| e.to_string())
}

pub async fn download_and_launch_minecraft(
    app: tauri::AppHandle,
    game_running: Arc<AtomicBool>,
    base_dir: PathBuf,
    mc_dir: PathBuf,
    version_id: String,
    username: String,
    custom_uuid: Option<String>,
    ram_mb: u32,
    fullscreen: bool,
    jvm_args: String,
    server: Option<String>,
    network_opt: bool,
) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| e.to_string())?;

    let top_json = ensure_version_json(&app, &client, &mc_dir, &version_id).await?;
    let base_json = if let Some(parent_id) = &top_json.inherits_from {
        Some(ensure_version_json(&app, &client, &mc_dir, parent_id).await?)
    } else {
        None
    };

    // Forge 1.20.1 worlds opened via "Open to LAN" use Mojang authentication by
    // default, which rejects offline Mino accounts with "Invalid session".
    // Install the bundled companion mod that disables authentication for the
    // integrated server only (see online.rs / companion/lan-offline).
    crate::online::ensure_lan_offline_mod(&mc_dir, &version_id);

    let jar_version_id = top_json
        .inherits_from
        .clone()
        .unwrap_or_else(|| top_json.id.clone());

    let ver_dir = mc_dir.join("versions").join(&jar_version_id);
    let natives_dir = ver_dir.join("natives");
    let libraries_dir = mc_dir.join("libraries");
    let assets_dir = mc_dir.join("assets");
    fs::create_dir_all(&ver_dir).map_err(|e| e.to_string())?;
    // Native DLLs from a previous run may be stale or for the wrong architecture
    if natives_dir.exists() {
        let _ = fs::remove_dir_all(&natives_dir);
    }
    fs::create_dir_all(&natives_dir).map_err(|e| e.to_string())?;

    let effective_json = base_json.as_ref().unwrap_or(&top_json);
    let java_major = top_json
        .java_version
        .as_ref()
        .or(effective_json.java_version.as_ref())
        .map(|j| j.major_version)
        .unwrap_or(8);

    let javaw_exe = ensure_java(&app, &client, &base_dir, java_major).await?;

    let client_jar = ver_dir.join(format!("{}.jar", jar_version_id));
    if !client_jar.exists() {
        let dl = effective_json
            .downloads
            .as_ref()
            .ok_or("Не найдена ссылка на client.jar")?;
        download_file_atomic(
            &app,
            &client,
            &dl.client.url,
            &client_jar,
            &format!("Скачивание Minecraft {}...", jar_version_id),
        )
        .await?;
    }

    // Collect & deduplicate libraries (child/modloader overrides parent by group:artifact)
    let mut seen_artifacts: HashSet<String> = HashSet::new();
    let mut classpath_entries: Vec<PathBuf> = Vec::new();
    let mut lib_downloads: Vec<(String, PathBuf, bool)> = Vec::new();

    let mut all_libs = Vec::new();
    all_libs.extend(top_json.libraries.iter());
    if let Some(bj) = &base_json {
        all_libs.extend(bj.libraries.iter());
    }

    for lib in all_libs {
        if !library_allowed_on_windows(&lib.rules) {
            continue;
        }
        let lib_name = lib.name.as_deref().unwrap_or("");
        if let Some(dl) = &lib.downloads {
            if let Some(art) = &dl.artifact {
                let is_native_jar = is_native_library_name(lib_name) || art.path.contains("-natives-windows");
                let dedup_key = lib
                    .name
                    .as_deref()
                    .and_then(maven_to_path)
                    .map(|(k, _)| k)
                    .unwrap_or_else(|| art.path.clone());
                if seen_artifacts.insert(dedup_key) {
                    let dest = libraries_dir.join(&art.path);
                    if !is_native_jar {
                        classpath_entries.push(dest.clone());
                    }
                    // Native jars must always be re-extracted so stale/missing DLLs get restored
                    if is_native_jar || !dest.exists() {
                        lib_downloads.push((art.url.clone(), dest, is_native_jar));
                    }
                }
            }
            if let (Some(natives_map), Some(classifiers)) = (&lib.natives, &dl.classifiers) {
                if let Some(win_key) = natives_map.get("windows") {
                    let arch_tag = if cfg!(target_arch = "aarch64") { "arm64" } else { "64" };
                    let resolved_key = win_key.replace("${arch}", arch_tag);
                    if let Some(nat_art) = classifiers.get(&resolved_key) {
                        let dest = libraries_dir.join(&nat_art.path);
                        lib_downloads.push((nat_art.url.clone(), dest, true));
                    }
                }
            }
        } else if let Some(name) = &lib.name {
            // Fabric / Forge style library without `downloads` object
            if is_native_library_name(name) {
                continue;
            }
            if let Some((dedup_key, rel_path)) = maven_to_path(name) {
                if seen_artifacts.insert(dedup_key) {
                    let dest = libraries_dir.join(&rel_path);
                    classpath_entries.push(dest.clone());
                    if !dest.exists() {
                        let base_url = lib
                            .url
                            .as_deref()
                            .unwrap_or("https://libraries.minecraft.net/");
                        let full_url = format!("{}{}", base_url.trim_end_matches('/'), format!("/{}", rel_path));
                        lib_downloads.push((full_url, dest, false));
                    }
                }
            }
        }
    }

    if !lib_downloads.is_empty() {
        let total = lib_downloads.len();
        let mut done_cnt = 0usize;
        let mut stream = stream::iter(lib_downloads.into_iter().map(|(url, dest, is_native)| {
            let nd = natives_dir.clone();
            let cl = client.clone();
            async move {
                if !dest.exists() {
                    if let Some(parent) = dest.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    if let Ok(resp) = cl.get(&url).send().await {
                        if resp.status().is_success() {
                            if let Ok(bytes) = resp.bytes().await {
                                let tmp = dest.with_extension("tmp");
                                if tokio::fs::write(&tmp, &bytes).await.is_ok() {
                                    let _ = fs::rename(&tmp, &dest);
                                }
                            }
                        }
                    }
                }
                if is_native && dest.exists() {
                    let _ = extract_natives(&dest, &nd);
                }
            }
        }))
        .buffer_unordered(6);

        while stream.next().await.is_some() {
            done_cnt += 1;
            if done_cnt % 6 == 0 || done_cnt == total {
                let pct = ((done_cnt as f64 / total as f64) * 100.0) as u8;
                emit_progress(&app, &format!("Библиотеки ({}/{})", done_cnt, total), pct, 0.0, 0.0, false);
            }
        }
    }

    // Download assets
    let asset_index = effective_json
        .asset_index
        .as_ref()
        .ok_or("Не найден assetIndex")?;

    let idx_dir = assets_dir.join("indexes");
    let obj_dir = assets_dir.join("objects");
    fs::create_dir_all(&idx_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&obj_dir).map_err(|e| e.to_string())?;

    let idx_path = idx_dir.join(format!("{}.json", asset_index.id));
    if !idx_path.exists() {
        let idx_text = client
            .get(&asset_index.url)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())?;
        fs::write(&idx_path, &idx_text).map_err(|e| e.to_string())?;
    }

    let idx_raw = fs::read_to_string(&idx_path).map_err(|e| e.to_string())?;
    let idx_json: AssetIndexJson = serde_json::from_str(&idx_raw).map_err(|e| e.to_string())?;
    let mut asset_tasks = Vec::new();
    for (_, obj) in idx_json.objects {
        let prefix = &obj.hash[..2];
        let dest = obj_dir.join(prefix).join(&obj.hash);
        if !dest.exists() {
            let url = format!("https://resources.download.minecraft.net/{}/{}", prefix, obj.hash);
            asset_tasks.push((url, dest));
        }
    }

    if !asset_tasks.is_empty() {
        let total = asset_tasks.len();
        let mut done_cnt = 0usize;
        let mut stream = stream::iter(asset_tasks.into_iter().map(|(url, dest)| {
            let cl = client.clone();
            async move {
                if let Some(parent) = dest.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Ok(resp) = cl.get(&url).send().await {
                    if resp.status().is_success() {
                        if let Ok(bytes) = resp.bytes().await {
                            let tmp = dest.with_extension("tmp");
                            if tokio::fs::write(&tmp, &bytes).await.is_ok() {
                                let _ = fs::rename(&tmp, &dest);
                            }
                        }
                    }
                }
            }
        }))
        .buffer_unordered(8);

        while stream.next().await.is_some() {
            done_cnt += 1;
            if done_cnt % 60 == 0 || done_cnt == total {
                let pct = ((done_cnt as f64 / total as f64) * 100.0) as u8;
                emit_progress(&app, &format!("Ресурсы и звуки ({}/{})", done_cnt, total), pct, 0.0, 0.0, false);
            }
        }
    }

    classpath_entries.push(client_jar);
    let cp = classpath_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(";");

    let uuid_to_use = custom_uuid
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| offline_uuid(&username));

    let natives_str = natives_dir.to_string_lossy().to_string();

    let mut vars = HashMap::new();
    vars.insert("${auth_player_name}", username.clone());
    vars.insert("${version_name}", top_json.id.clone());
    vars.insert("${game_directory}", mc_dir.to_string_lossy().to_string());
    vars.insert("${assets_root}", assets_dir.to_string_lossy().to_string());
    vars.insert("${game_assets}", assets_dir.to_string_lossy().to_string());
    vars.insert("${assets_index_name}", asset_index.id.clone());
    vars.insert("${auth_uuid}", uuid_to_use);
    vars.insert("${auth_access_token}", "0".to_string());
    vars.insert("${clientid}", String::new());
    vars.insert("${auth_xuid}", String::new());
    vars.insert("${user_type}", "legacy".to_string());
    vars.insert("${launcher_name}", "Mino".to_string());
    vars.insert("${launcher_version}", "1.0.0".to_string());
    vars.insert("${library_directory}", libraries_dir.to_string_lossy().to_string());
    vars.insert("${classpath_separator}", ";".to_string());
    vars.insert("${natives_directory}", natives_str.clone());
    vars.insert("${resolution_width}", "854".to_string());
    vars.insert("${resolution_height}", "480".to_string());
    vars.insert(
        "${version_type}",
        top_json
            .vtype
            .clone()
            .or_else(|| effective_json.vtype.clone())
            .unwrap_or_else(|| "release".to_string()),
    );
    vars.insert("${user_properties}", "{}".to_string());

    let mut game_args: Vec<String> = Vec::new();
    if let Some(mc_args_str) = &effective_json.minecraft_arguments {
        for part in mc_args_str.split_whitespace() {
            game_args.push(replace_placeholders(part, &vars));
        }
    } else if let Some(args) = &effective_json.arguments {
        if let Some(game) = &args.game {
            for item in game {
                for s in arg_values_for_windows(item) {
                    game_args.push(replace_placeholders(&s, &vars));
                }
            }
        }
    }
    if let Some(child_args) = &top_json.arguments {
        if let Some(game) = &child_args.game {
            for item in game {
                for s in arg_values_for_windows(item) {
                    let resolved = replace_placeholders(&s, &vars);
                    if !game_args.contains(&resolved) {
                        game_args.push(resolved);
                    }
                }
            }
        }
    }

    if fullscreen {
        game_args.push("--fullscreen".to_string());
    }
    // Quick Play (Minecraft 1.20+): jump straight onto a friend's server.
    if let Some(addr) = server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        game_args.push("--quickPlayMultiplayer".to_string());
        game_args.push(addr.to_string());
    }

    // JVM arguments declared by the version JSON (parent first, then modloader).
    // Modern versions rely on them for `--enable-native-access`, native paths, etc.
    let mut json_jvm_args: Vec<String> = Vec::new();
    let mut jvm_sources: Vec<&VersionJson> = Vec::new();
    if let Some(bj) = &base_json {
        jvm_sources.push(bj);
    }
    jvm_sources.push(&top_json);
    for vj in jvm_sources {
        if let Some(args) = &vj.arguments {
            if let Some(jvm) = &args.jvm {
                for item in jvm {
                    for raw in arg_values_for_windows(item) {
                        let resolved = normalize_native_path(&replace_placeholders(&raw, &vars), &natives_str);
                        let is_classpath_flag = resolved == "-cp"
                            || resolved == "-classpath"
                            || resolved == cp
                            || resolved.contains("${classpath}");
                        let is_native_prop = resolved.starts_with("-Djava.library.path=")
                            || resolved.starts_with("-Dorg.lwjgl.system.SharedLibraryExtractPath=");
                        if is_classpath_flag || is_native_prop || resolved.trim().is_empty() {
                            continue;
                        }
                        // Never deduplicate JVM option tokens: flags like `--add-opens` and
                        // `--add-exports` legitimately repeat for different values, and dropping
                        // the repeated flag leaves its value to be parsed as the main class.
                        let mut resolved = resolved;
                        // Forge 1.20.1 uses BootstrapLauncher/ModLauncher: the vanilla jar
                        // (`<parent>.jar`) must be excluded from the module layer, otherwise both
                        // the patched and vanilla jars become modules exporting the same packages.
                        if let Some(list) = resolved.strip_prefix("-DignoreList=") {
                            let base_jar = format!("{}.jar", jar_version_id);
                            if !list.split(',').any(|entry| entry == base_jar) {
                                resolved = format!("{},{}", resolved, base_jar);
                            }
                        }
                        json_jvm_args.push(resolved);
                    }
                }
            }
        }
    }

    let main_class = top_json
        .main_class
        .clone()
        .or_else(|| effective_json.main_class.clone())
        .ok_or("Не найден mainClass")?;

    emit_progress(&app, &format!("Запуск Minecraft {}...", version_id), 100, 0.0, 0.0, true);

    let safe_ram = ram_mb.clamp(1024, 16384);
    let mut cmd = Command::new(&javaw_exe);
    cmd.current_dir(&mc_dir);
    cmd.arg(format!("-Xmx{}M", safe_ram));
    cmd.arg("-Xms512M");
    cmd.arg("-XX:+UnlockExperimentalVMOptions");
    cmd.arg("-XX:+UseG1GC");
    cmd.arg("-XX:G1NewSizePercent=20");
    cmd.arg("-XX:G1ReservePercent=20");
    cmd.arg("-XX:MaxGCPauseMillis=50");
    cmd.arg("-Dlog4j2.formatMsgNoLookups=true");
    // Network optimisation: force IPv4 so Radmin VPN / LAN connections are
    // never stuck on an unreachable IPv6 route, and lower GC pauses.
    if network_opt {
        cmd.arg("-Djava.net.preferIPv4Stack=true");
        cmd.arg("-Djava.net.preferIPv4Addresses=true");
        cmd.arg("-XX:+ParallelRefProcEnabled");
    }
    for jarg in jvm_args.split_whitespace() {
        if !jarg.is_empty() && jarg != "-XX:+UseG1GC" {
            cmd.arg(jarg);
        }
    }
    for jarg in &json_jvm_args {
        cmd.arg(jarg);
    }
    cmd.arg(format!("-Djava.library.path={}", natives_str));
    cmd.arg(format!("-Dorg.lwjgl.librarypath={}", natives_str));
    cmd.arg(format!("-Dorg.lwjgl.system.SharedLibraryExtractPath={}", natives_str));
    cmd.arg("-cp");
    cmd.arg(&cp);
    cmd.arg(&main_class);
    cmd.args(&game_args);
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::piped());
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child: Child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить Minecraft {}: {}", version_id, e))?;

    game_running.store(true, Ordering::SeqCst);
    let _ = app.emit(
        "game-status",
        GameStatusEvent {
            running: true,
            version: Some(version_id.clone()),
            crash_reason: None,
        },
    );

    let app_wait = app.clone();
    let flag_wait = game_running.clone();
    let logs_dir = mc_dir.join("logs");
    std::thread::spawn(move || {
        let output = child.wait_with_output();
        flag_wait.store(false, Ordering::SeqCst);
        let crash_reason = match output {
            Ok(out) if !out.status.success() => {
                let err_txt = String::from_utf8_lossy(&out.stderr).to_string();
                let log_tail = fs::read_to_string(logs_dir.join("latest.log")).ok().and_then(|log| {
                    let interesting: Vec<&str> = log
                        .lines()
                        .filter(|l| {
                            let t = l.to_lowercase();
                            t.contains("exception")
                                || t.contains("error")
                                || t.contains("caused by")
                                || t.contains("failed")
                        })
                        .collect();
                    if interesting.is_empty() {
                        None
                    } else {
                        let start = interesting.len().saturating_sub(3);
                        Some(interesting[start..].join(" | "))
                    }
                });

                let fallback = {
                    let tail: Vec<&str> = err_txt
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .rev()
                        .take(4)
                        .collect();
                    if tail.is_empty() {
                        format!("Игра завершилась с кодом {:?}", out.status.code())
                    } else {
                        tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
                    }
                };

                Some(log_tail.unwrap_or(fallback))
            }
            _ => None,
        };
        let _ = app_wait.emit(
            "game-status",
            GameStatusEvent {
                running: false,
                version: None,
                crash_reason,
            },
        );
    });

    Ok(format!("Minecraft {} запущен ({})!", version_id, username))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn appdata() -> PathBuf {
        PathBuf::from(std::env::var("APPDATA").unwrap())
    }

    #[test]
    fn extracts_lwjgl_natives_preserving_layout() {
        let jar = appdata().join(".minecraft/libraries/org/lwjgl/lwjgl/3.4.3/lwjgl-3.4.3-natives-windows.jar");
        if !jar.exists() {
            return;
        }
        let out = std::env::temp_dir().join("mino_natives_test");
        let _ = fs::remove_dir_all(&out);
        extract_natives(&jar, &out).unwrap();
        assert!(out.join("windows/x64/org/lwjgl/lwjgl.dll").exists());
    }

    #[test]
    fn resolves_windows_jvm_args_from_version_json() {
        let path = appdata().join(".minecraft/versions/26.3/26.3.json");
        if !path.exists() {
            return;
        }
        let raw = fs::read_to_string(&path).unwrap();
        let vj: VersionJson = serde_json::from_str(&raw).unwrap();
        let jvm = vj.arguments.unwrap().jvm.unwrap();
        let mut collected = Vec::new();
        for item in jvm {
            collected.extend(arg_values_for_windows(&item));
        }
        assert!(collected.iter().any(|a| a == "--enable-native-access=ALL-UNNAMED"));
        assert!(collected.iter().any(|a| a == "-XX:StackShadowPages=32"));
        // macOS-only and x86-only flags must be dropped
        assert!(!collected.iter().any(|a| a == "-XstartOnFirstThread"));
        assert!(!collected.iter().any(|a| a == "-Xss1M"));

        let natives = "C:/natives";
        let norm = normalize_native_path("-Djna.tmpdir=${natives_directory}/jna", natives);
        assert_eq!(norm, "-Djna.tmpdir=C:/natives");
    }

    #[test]
    fn native_jar_detection() {
        assert!(is_native_library_name("org.lwjgl:lwjgl:3.4.3:natives-windows"));
        assert!(is_native_library_name("com.mojang:jtracy:1.14.38:natives-windows"));
        assert!(!is_native_library_name("org.lwjgl:lwjgl:3.4.3"));
        assert!(!is_native_library_name("net.fabricmc:fabric-loader:0.20.1"));
    }
}
