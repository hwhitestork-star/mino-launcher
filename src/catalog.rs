//! Unified project search/download across several open mod catalogues:
//! - Modrinth (official open API)
//! - CurseForge (via the open, keyless api.curse.tools mirror/proxy)
//!
//! The `source` argument selects the catalogue ("modrinth", "curseforge" or "all").

use crate::{content_dir, http_client, DownloadProgressPayload, LocalFileItem, ModrinthHitRaw};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tauri::Emitter;
use tokio::io::AsyncWriteExt;

const CF_BASE: &str = "https://api.curse.tools/v1/cf";

#[derive(Serialize, Clone)]
pub struct ProjectHit {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub author: String,
    pub latest_version: Option<String>,
    pub source: String,
}

impl From<ModrinthHitRaw> for ProjectHit {
    fn from(h: ModrinthHitRaw) -> Self {
        Self {
            project_id: h.project_id,
            title: h.title,
            description: h.description,
            icon_url: h.icon_url,
            downloads: h.downloads,
            author: h.author,
            latest_version: h.latest_version,
            source: "modrinth".to_string(),
        }
    }
}

#[derive(Deserialize)]
struct CfSearchResponse {
    #[serde(default)]
    data: Vec<CfMod>,
}

#[derive(Deserialize)]
struct CfMod {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(rename = "downloadCount", default)]
    download_count: u64,
    #[serde(default)]
    authors: Vec<CfAuthor>,
    #[serde(default)]
    logo: Option<CfLogo>,
    #[serde(rename = "latestFilesIndexes", default)]
    latest_files_indexes: Vec<CfFileIndex>,
}

#[derive(Deserialize)]
struct CfAuthor {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct CfLogo {
    #[serde(rename = "thumbnailUrl", default)]
    thumbnail_url: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct CfFileIndex {
    #[serde(rename = "gameVersion", default)]
    game_version: String,
    #[serde(default)]
    filename: String,
}

#[derive(Deserialize)]
struct CfFilesResponse {
    #[serde(default)]
    data: Vec<CfFile>,
}

#[derive(Deserialize, Clone)]
struct CfFile {
    id: u64,
    #[serde(rename = "fileName", default)]
    file_name: String,
    #[serde(rename = "releaseType", default)]
    release_type: u8,
    #[serde(rename = "downloadUrl", default)]
    download_url: Option<String>,
    #[serde(rename = "gameVersions", default)]
    game_versions: Vec<String>,
    #[serde(rename = "modLoader", default)]
    mod_loader: Option<u32>,
}

#[derive(Deserialize)]
struct CfDownloadUrl {
    data: String,
}

fn cf_class_id(project_type: &str) -> u32 {
    match project_type {
        "modpack" | "modpacks" => 4546,
        "resourcepack" | "resourcepacks" => 12,
        "shader" | "shaders" => 6552,
        _ => 6,
    }
}

fn clean_game_version(game_version: Option<&str>) -> Option<&str> {
    game_version
        .map(|s| s.strip_prefix("fabric-").unwrap_or(s))
        .filter(|s| !s.is_empty())
}

async fn cf_search_once(
    client: &reqwest::Client,
    class_id: u32,
    query: &str,
    gv: Option<&str>,
    loader: Option<u32>,
    limit: u32,
) -> Result<Vec<CfMod>, String> {
    let mut params: Vec<(&str, String)> = vec![
        ("gameId", "432".to_string()),
        ("classId", class_id.to_string()),
        ("searchFilter", query.to_string()),
        ("pageSize", limit.clamp(1, 50).to_string()),
        ("index", "0".to_string()),
        ("sortField", "2".to_string()),
        ("sortOrder", "desc".to_string()),
    ];
    if let Some(g) = gv {
        params.push(("gameVersion", g.to_string()));
    }
    if let Some(l) = loader {
        params.push(("modLoaderType", l.to_string()));
    }

    let resp = client
        .get(format!("{}/mods/search", CF_BASE))
        .query(&params)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("CurseForge API: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("CurseForge API ответил HTTP {}", resp.status()));
    }
    let parsed: CfSearchResponse = resp
        .json()
        .await
        .map_err(|e| format!("CurseForge API: {e}"))?;
    Ok(parsed.data)
}

async fn search_curseforge(
    project_type: &str,
    query: &str,
    game_version: Option<&str>,
    limit: u32,
) -> Result<Vec<ProjectHit>, String> {
    let client = http_client()?;
    let class_id = cf_class_id(project_type);
    let gv = clean_game_version(game_version);
    // 4 = Fabric in the CurseForge API. Only mods need a loader filter.
    let loader = if class_id == 6 { Some(4u32) } else { None };

    let mut mods = cf_search_once(&client, class_id, query, gv, loader, limit).await?;
    if mods.is_empty() && (gv.is_some() || loader.is_some()) {
        // Be forgiving: if the version/loader-filtered query is empty, fall back to the whole class.
        mods = cf_search_once(&client, class_id, query, None, None, limit).await?;
    }

    Ok(mods
        .into_iter()
        .map(|m| {
            let icon = m.logo.and_then(|l| l.thumbnail_url.or(l.url));
            let author = m
                .authors
                .into_iter()
                .find(|a| !a.name.trim().is_empty())
                .map(|a| a.name)
                .unwrap_or_else(|| "CurseForge".to_string());
            let latest = m.latest_files_indexes.first().map(|i| {
                if i.filename.trim().is_empty() {
                    i.game_version.clone()
                } else {
                    i.filename.clone()
                }
            });
            ProjectHit {
                project_id: m.id.to_string(),
                title: m.name,
                description: m.summary,
                icon_url: icon,
                downloads: m.download_count,
                author,
                latest_version: latest,
                source: "curseforge".to_string(),
            }
        })
        .collect())
}

/// Search one catalogue or all of them at once.
#[tauri::command]
pub async fn search_projects(
    source: String,
    project_type: String,
    query: String,
    game_version: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<ProjectHit>, String> {
    let lim = limit.unwrap_or(18).clamp(1, 50);
    match source.as_str() {
        "curseforge" => search_curseforge(&project_type, &query, game_version.as_deref(), lim).await,
        "all" => {
            let (modrinth_res, cf_res) = futures_util::future::join(
                crate::search_modrinth(
                    project_type.clone(),
                    query.clone(),
                    game_version.clone(),
                    Some(lim),
                ),
                search_curseforge(&project_type, &query, game_version.as_deref(), lim),
            )
            .await;
            match (modrinth_res, cf_res) {
                (Ok(m), Ok(c)) => {
                    let mut merged: Vec<ProjectHit> = m
                        .into_iter()
                        .map(ProjectHit::from)
                        .chain(c.into_iter())
                        .collect();
                    merged.sort_by(|a, b| b.downloads.cmp(&a.downloads));
                    merged.truncate(lim as usize);
                    Ok(merged)
                }
                (Ok(m), Err(_)) => Ok(m.into_iter().map(ProjectHit::from).collect()),
                (Err(_), Ok(c)) => Ok(c),
                (Err(e1), Err(e2)) => Err(format!("Modrinth: {e1}; CurseForge: {e2}")),
            }
        }
        _ => crate::search_modrinth(project_type, query, game_version, Some(lim))
            .await
            .map(|hits| hits.into_iter().map(ProjectHit::from).collect()),
    }
}

async fn stream_download(
    app: &tauri::AppHandle,
    client: &reqwest::Client,
    url: &str,
    dest_path: &Path,
    title: &str,
    filename: &str,
) -> Result<u64, String> {
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| format!("Ошибка скачивания {filename}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Сервер отдал HTTP {} при скачивании {}",
            resp.status(),
            filename
        ));
    }

    let total_bytes = resp.content_length().unwrap_or(0);
    let total_mb = total_bytes as f64 / (1024.0 * 1024.0);

    let mut out = tokio::fs::File::create(dest_path)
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
                label: format!("Загрузка: {}", filename),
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
    Ok(downloaded)
}

fn cf_file_is_fabric(file: &CfFile) -> bool {
    file.mod_loader == Some(4)
        || file
            .game_versions
            .iter()
            .any(|g| g.eq_ignore_ascii_case("fabric"))
}

async fn cf_fetch_files(
    client: &reqwest::Client,
    mod_id: &str,
    gv: Option<&str>,
    loader: Option<u32>,
) -> Result<Vec<CfFile>, String> {
    let mut params: Vec<(&str, String)> =
        vec![("pageSize", "50".to_string()), ("index", "0".to_string())];
    if let Some(g) = gv {
        params.push(("gameVersion", g.to_string()));
    }
    if let Some(l) = loader {
        params.push(("modLoaderType", l.to_string()));
    }
    let url = format!("{}/mods/{}/files", CF_BASE, mod_id);
    let resp = client
        .get(&url)
        .query(&params)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("CurseForge API: {e}"))?;
    if resp.status().as_u16() == 404 {
        return Ok(Vec::new());
    }
    if !resp.status().is_success() {
        return Err(format!("CurseForge API ответил HTTP {}", resp.status()));
    }
    let parsed: CfFilesResponse = resp
        .json()
        .await
        .map_err(|e| format!("CurseForge API: {e}"))?;
    Ok(parsed.data)
}

async fn download_curseforge_project(
    app: tauri::AppHandle,
    project_id: String,
    project_type: String,
    title: String,
    game_version: Option<String>,
) -> Result<LocalFileItem, String> {
    let client = http_client()?;
    let mod_id: u64 = project_id
        .trim()
        .parse()
        .map_err(|_| "Некорректный ID проекта CurseForge".to_string())?;
    let mod_id_s = mod_id.to_string();
    let clean_gv = clean_game_version(game_version.as_deref());
    let loader = if project_type == "mod" {
        Some(4u32)
    } else {
        None
    };

    let mut files = match clean_gv {
        Some(g) => cf_fetch_files(&client, &mod_id_s, Some(g), loader).await?,
        None => cf_fetch_files(&client, &mod_id_s, None, loader).await?,
    };
    if files.is_empty() && (clean_gv.is_some() || loader.is_some()) {
        files = cf_fetch_files(&client, &mod_id_s, None, None).await?;
    }
    if files.is_empty() {
        return Err(format!("У проекта «{}» нет доступных файлов на CurseForge", title));
    }

    let fabric_files: Vec<&CfFile> = if project_type == "mod" {
        files.iter().filter(|f| cf_file_is_fabric(f)).collect()
    } else {
        files.iter().collect()
    };
    let candidates: Vec<&CfFile> = if fabric_files.is_empty() {
        files.iter().collect()
    } else {
        fabric_files
    };

    let gv_matches = |f: &&CfFile| match clean_gv {
        Some(g) => f.game_versions.iter().any(|x| x == g),
        None => true,
    };
    let picked = candidates
        .iter()
        .copied()
        .find(|f| gv_matches(f) && f.release_type == 1)
        .or_else(|| candidates.iter().copied().find(gv_matches))
        .or_else(|| {
            candidates
                .iter()
                .copied()
                .find(|f| f.release_type == 1)
        })
        .or_else(|| candidates.first().copied())
        .ok_or_else(|| "Не удалось выбрать файл для скачивания".to_string())?;

    let download_url = match picked
        .download_url
        .clone()
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
    {
        Some(u) => u,
        None => {
            let api_url = format!(
                "{}/mods/{}/files/{}/download-url",
                CF_BASE, mod_id, picked.id
            );
            let r = client
                .get(&api_url)
                .header("Accept", "application/json")
                .timeout(Duration::from_secs(20))
                .send()
                .await
                .map_err(|e| format!("CurseForge API: {e}"))?;
            if !r.status().is_success() {
                return Err(format!(
                    "Не удалось получить ссылку на скачивание (HTTP {})",
                    r.status()
                ));
            }
            let parsed: CfDownloadUrl = r.json().await.map_err(|e| e.to_string())?;
            parsed.data
        }
    };

    let filename = Path::new(&picked.file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("curseforge-{}.jar", picked.id));

    let dest_dir = content_dir(&project_type)?;

    // Remove an older jar of the same mod prefix (keeps only one version installed).
    if project_type == "mod" {
        let lower_new = filename.to_lowercase();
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

    let dest_path = dest_dir.join(&filename);
    let downloaded = stream_download(&app, &client, &download_url, &dest_path, &title, &filename).await?;

    Ok(LocalFileItem {
        name: filename,
        size_kb: (downloaded / 1024).max(1),
        path: dest_path.to_string_lossy().to_string(),
    })
}

/// Unified download command: dispatches to Modrinth or CurseForge based on `source`.
#[tauri::command]
pub async fn download_project(
    app: tauri::AppHandle,
    source: String,
    project_id: String,
    project_type: String,
    title: String,
    game_version: Option<String>,
) -> Result<LocalFileItem, String> {
    if source == "curseforge" {
        download_curseforge_project(app, project_id, project_type, title, game_version).await
    } else {
        crate::download_modrinth_project(app, project_id, project_type, title, game_version).await
    }
}
