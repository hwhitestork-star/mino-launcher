use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{appdata_dir, content_dir, http_client};

const MOSAICARY_API: &str = "https://mosaicary.com/api/skins";
const MOSAICARY_SITE: &str = "https://mosaicary.com/skins";
const CSL_PROJECT_ID: &str = "idMHQ4n2";

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct SkinState {
    /// Human readable name of the skin (catalog name, nickname or file name)
    #[serde(default)]
    pub name: String,
    /// classic | slim
    #[serde(default)]
    pub model: String,
    /// Where the skin came from (Mosaicary, Игрок (Mojang), Файл, ...)
    #[serde(default)]
    pub source: String,
    /// 3D render / preview image URL, or a data: URL for uploaded local skins
    #[serde(default)]
    pub preview_url: String,
    /// Original remote PNG URL (if any)
    #[serde(default)]
    pub png_url: Option<String>,
    /// Absolute path to the saved PNG on disk
    #[serde(default)]
    pub png_path: String,
    /// Minecraft username this skin was last written for
    #[serde(default)]
    pub applied_to: String,
    /// Catalog item id (if the skin came from a catalog)
    #[serde(default)]
    pub skin_id: Option<String>,
    /// Whether CustomSkinLoader mod is present in .minecraft/mods
    #[serde(default)]
    pub csl_installed: bool,
}

#[derive(Serialize)]
pub struct SkinCatalogItem {
    pub id: String,
    pub name: String,
    pub author: String,
    pub preview_url: String,
    pub png_url: String,
    pub arms: String,
    pub downloads: u64,
    pub likes: u64,
    pub category: String,
    pub tags: Vec<String>,
}

#[derive(Serialize)]
pub struct SkinSearchResult {
    pub total: u64,
    pub page: u32,
    pub pages: u32,
    pub items: Vec<SkinCatalogItem>,
    pub credit_text: String,
    pub credit_url: String,
}

#[derive(Deserialize)]
struct MosaicaryResponse {
    #[serde(default)]
    total: u64,
    #[serde(default)]
    page: u32,
    #[serde(default)]
    pages: u32,
    #[serde(default)]
    skins: Vec<MosaicarySkin>,
}

#[derive(Deserialize)]
struct MosaicaryPublisher {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct MosaicarySkin {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    publisher: Option<MosaicaryPublisher>,
    #[serde(default)]
    picture: String,
    #[serde(default)]
    png: String,
    #[serde(default)]
    arms: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default)]
    category: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Serialize)]
pub struct ResolvedSkin {
    pub name: String,
    pub uuid: String,
    pub model: String,
    pub skin_url: String,
    pub preview_url: String,
    pub source: String,
}

#[derive(Deserialize)]
struct MojangUser {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct MojangSession {
    #[serde(default)]
    properties: Vec<MojangProperty>,
}

#[derive(Deserialize)]
struct MojangProperty {
    name: String,
    value: String,
}

#[derive(Deserialize)]
struct TexturePayload {
    textures: TextureMap,
}

#[derive(Deserialize)]
struct TextureMap {
    #[serde(rename = "SKIN")]
    skin: Option<TextureSkin>,
}

#[derive(Deserialize)]
struct TextureSkin {
    url: String,
    #[serde(default)]
    metadata: Option<TextureMetadata>,
}

#[derive(Deserialize)]
struct TextureMetadata {
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
struct AllMcProfile {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    skin: Option<AllMcSkin>,
    #[serde(default)]
    body: String,
}

#[derive(Deserialize)]
struct AllMcSkin {
    url: String,
    #[serde(default)]
    model: String,
}

#[derive(Deserialize)]
struct CslVersion {
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    files: Vec<CslFile>,
}

#[derive(Deserialize)]
struct CslFile {
    url: String,
    filename: String,
    #[serde(default)]
    primary: bool,
}

/// Search the open Mosaicary skin catalogue (no API key required, large catalog).
#[tauri::command]
pub async fn search_skins(
    query: String,
    page: Option<u32>,
    sort: Option<String>,
    arms: Option<String>,
) -> Result<SkinSearchResult, String> {
    let client = http_client()?;
    let sort_value = match sort.as_deref() {
        Some("new") => "new",
        Some("downloads") => "downloads",
        _ => "popular",
    };
    let arms_value = match arms.as_deref() {
        Some("classic") => Some("classic"),
        Some("slim") => Some("slim"),
        _ => None,
    };
    let page_value = page.unwrap_or(1).max(1);

    let mut params: Vec<(&str, String)> = vec![
        ("q", query.trim().to_string()),
        ("per", "24".to_string()),
        ("page", page_value.to_string()),
        ("size", "64".to_string()),
        ("source", "all".to_string()),
        ("sort", sort_value.to_string()),
    ];
    if let Some(a) = arms_value {
        params.push(("arms", a.to_string()));
    }

    let resp = client
        .get(MOSAICARY_API)
        .query(&params)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("Mosaicary API: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Mosaicary API ответил HTTP {}", resp.status()));
    }
    let data: MosaicaryResponse = resp
        .json()
        .await
        .map_err(|e| format!("Mosaicary API: {e}"))?;

    let items = data
        .skins
        .into_iter()
        .map(|s| {
            let author = s
                .by
                .filter(|b| !b.trim().is_empty())
                .or_else(|| {
                    s.publisher
                        .and_then(|p| (!p.name.trim().is_empty()).then_some(p.name))
                })
                .unwrap_or_else(|| "Mosaicary".to_string());
            let preview = if s.picture.trim().is_empty() {
                s.png.clone()
            } else {
                s.picture
            };
            let arms = if s.arms.eq_ignore_ascii_case("slim") {
                "slim".to_string()
            } else {
                "classic".to_string()
            };
            SkinCatalogItem {
                id: s.id,
                name: if s.name.trim().is_empty() {
                    "Без названия".to_string()
                } else {
                    s.name
                },
                author,
                preview_url: preview,
                png_url: s.png,
                arms,
                downloads: s.downloads,
                likes: s.likes,
                category: s.category,
                tags: s.tags,
            }
        })
        .collect();

    Ok(SkinSearchResult {
        total: data.total,
        page: data.page.max(1),
        pages: data.pages,
        items,
        credit_text: "Каталог скинов: Mosaicary".to_string(),
        credit_url: MOSAICARY_SITE.to_string(),
    })
}

/// Resolve a Minecraft nickname to its skin texture (Mojang session API, with fallbacks).
#[tauri::command]
pub async fn resolve_skin_nick(nick: String) -> Result<ResolvedSkin, String> {
    let nick = nick.trim().trim_start_matches('@').to_string();
    if nick.is_empty() {
        return Err("Введите ник игрока".to_string());
    }
    let allowed = nick
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !allowed || nick.len() > 24 {
        return Err("Некорректный ник игрока".to_string());
    }

    let client = http_client()?;

    // 1) Official Mojang API (works for licensed accounts)
    if nick.len() <= 16 {
        let user_url = format!("https://api.mojang.com/users/profiles/minecraft/{}", nick);
        if let Ok(resp) = client
            .get(&user_url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(user) = resp.json::<MojangUser>().await {
                    let session_url = format!(
                        "https://sessionserver.mojang.com/session/minecraft/profile/{}",
                        user.id
                    );
                    if let Ok(sresp) = client
                        .get(&session_url)
                        .timeout(Duration::from_secs(12))
                        .send()
                        .await
                    {
                        if sresp.status().is_success() {
                            if let Ok(session) = sresp.json::<MojangSession>().await {
                                if let Some(prop) = session
                                    .properties
                                    .iter()
                                    .find(|p| p.name == "textures")
                                {
                                    if let Ok(decoded) = decode_base64(&prop.value) {
                                        if let Ok(payload) =
                                            serde_json::from_slice::<TexturePayload>(&decoded)
                                        {
                                            if let Some(skin) = payload.textures.skin {
                                                let model = skin
                                                    .metadata
                                                    .and_then(|m| m.model)
                                                    .unwrap_or_default();
                                                return Ok(ResolvedSkin {
                                                    preview_url: format!(
                                                        "https://mc-heads.net/body/{}/140",
                                                        user.name
                                                    ),
                                                    name: user.name,
                                                    uuid: user.id,
                                                    model: if model.eq_ignore_ascii_case("slim") {
                                                        "slim".to_string()
                                                    } else {
                                                        "classic".to_string()
                                                    },
                                                    skin_url: skin.url,
                                                    source: "Mojang".to_string(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 2) AllMCSkins profile API
    let all_url = format!("https://allmcskins.com/api/v1/profile/{}", nick);
    if let Ok(resp) = client
        .get(&all_url)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(profile) = resp.json::<AllMcProfile>().await {
                if let Some(skin) = profile.skin {
                    let display_name = if profile.name.is_empty() {
                        nick.clone()
                    } else {
                        profile.name
                    };
                    let preview = if profile.body.trim().is_empty() {
                        format!("https://allmcskins.com/api/v1/body/{}/", profile.uuid)
                    } else {
                        profile.body
                    };
                    return Ok(ResolvedSkin {
                        preview_url: preview,
                        name: display_name,
                        uuid: profile.uuid,
                        model: if skin.model.eq_ignore_ascii_case("slim") {
                            "slim".to_string()
                        } else {
                            "classic".to_string()
                        },
                        skin_url: skin.url,
                        source: "AllMCSkins".to_string(),
                    });
                }
            }
        }
    }

    // 3) mc-heads.net fallback
    let skin_url = format!("https://mc-heads.net/skin/{}", nick);
    if let Ok(resp) = client
        .get(&skin_url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(bytes) = resp.bytes().await {
                if png_dimensions(&bytes).is_some() {
                    return Ok(ResolvedSkin {
                        name: nick.clone(),
                        uuid: String::new(),
                        model: "classic".to_string(),
                        skin_url,
                        preview_url: format!("https://mc-heads.net/body/{}/140", nick),
                        source: "mc-heads.net".to_string(),
                    });
                }
            }
        }
    }

    Err(format!(
        "Скин для ника «{}» не найден. Проверь ник, выбери скин из каталога или загрузи свой PNG.",
        nick
    ))
}

/// Download a skin PNG from a URL, save it and apply it to the selected Minecraft profile.
#[tauri::command]
pub async fn apply_skin(
    url: String,
    name: String,
    model: Option<String>,
    source: Option<String>,
    preview_url: Option<String>,
    username: String,
    skin_id: Option<String>,
) -> Result<SkinState, String> {
    let client = http_client()?;
    let bytes = download_png(&client, &url).await?;
    let csl_installed = ensure_custom_skin_loader(&client).await.unwrap_or(false);
    let clean_name = if name.trim().is_empty() {
        "Скин".to_string()
    } else {
        name.trim().to_string()
    };
    apply_skin_bytes(
        &bytes,
        &clean_name,
        model.as_deref().unwrap_or("classic"),
        source.as_deref().unwrap_or("Каталог"),
        preview_url,
        &username,
        Some(url),
        skin_id,
        csl_installed,
    )
}

/// Apply one of the PNG files that were uploaded into the launcher's skins folder.
#[tauri::command]
pub async fn apply_local_skin(filename: String, username: String) -> Result<SkinState, String> {
    let safe_file = Path::new(&filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if safe_file.is_empty()
        || safe_file != filename
        || !safe_file.to_lowercase().ends_with(".png")
    {
        return Err("Некорректное имя файла скина".to_string());
    }
    let path = content_dir("skin")?.join(&filename);
    let bytes = fs::read(&path).map_err(|e| format!("Не удалось прочитать файл скина: {e}"))?;
    let client = http_client()?;
    let csl_installed = ensure_custom_skin_loader(&client).await.unwrap_or(false);
    let name = Path::new(&filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Мой скин")
        .to_string();
    apply_skin_bytes(
        &bytes,
        &name,
        "classic",
        "Файл",
        None,
        &username,
        None,
        None,
        csl_installed,
    )
}

#[tauri::command]
pub fn get_skin_state() -> Result<Option<SkinState>, String> {
    let Some(mut state) = load_skin_state()? else {
        return Ok(None);
    };
    if !Path::new(&state.png_path).exists() {
        return Ok(None);
    }
    state.csl_installed = has_custom_skin_loader();
    Ok(Some(state))
}

fn skin_state_file() -> Result<PathBuf, String> {
    Ok(appdata_dir()?.join("MinoLauncher").join("skin_state.json"))
}

fn load_skin_state() -> Result<Option<SkinState>, String> {
    let path = skin_state_file()?;
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    Ok(serde_json::from_str::<SkinState>(&raw).ok())
}

fn save_skin_state(state: &SkinState) -> Result<(), String> {
    let path = skin_state_file()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())
}

fn safe_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if cleaned.is_empty() {
        "player".to_string()
    } else {
        cleaned
    }
}

fn normalize_model(model: &str) -> String {
    if model.to_lowercase().contains("slim") {
        "slim".to_string()
    } else {
        "classic".to_string()
    }
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.len() > 24 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_png(bytes) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

async fn download_png(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let u = url.trim();
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return Err("Некорректная ссылка на скин".to_string());
    }
    let resp = client
        .get(u)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Не удалось скачать скин: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Сервер скинов ответил HTTP {}", resp.status()));
    }
    if let Some(len) = resp.content_length() {
        if len > 4 * 1024 * 1024 {
            return Err("Файл скина слишком большой (максимум 4 МБ)".to_string());
        }
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Ошибка загрузки скина: {e}"))?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Файл скина слишком большой (максимум 4 МБ)".to_string());
    }
    Ok(bytes.to_vec())
}

/// Copy the PNG into `.minecraft/CustomSkinLoader/LocalSkin/skins/<username>.png`.
/// CustomSkinLoader 15.x auto-detects the classic/slim model from the texture itself.
fn write_csl_local_skin(
    mc_dir: &Path,
    username: &str,
    png_path: &Path,
    prev_username: Option<&str>,
) -> Result<(), String> {
    let dir = mc_dir
        .join("CustomSkinLoader")
        .join("LocalSkin")
        .join("skins");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let user = safe_name(username);
    let target = dir.join(format!("{}.png", user));
    fs::copy(png_path, &target).map_err(|e| e.to_string())?;

    if let Some(prev) = prev_username {
        let prev = prev.trim();
        if !prev.is_empty() {
            let prev_safe = safe_name(prev);
            if !prev_safe.eq_ignore_ascii_case(&user) {
                let old = dir.join(format!("{}.png", prev_safe));
                if old.exists() {
                    let _ = fs::remove_file(old);
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_skin_bytes(
    bytes: &[u8],
    name: &str,
    model: &str,
    source: &str,
    preview_url: Option<String>,
    username: &str,
    png_url: Option<String>,
    skin_id: Option<String>,
    csl_installed: bool,
) -> Result<SkinState, String> {
    match png_dimensions(bytes) {
        Some((w, h)) if w >= 64 && h >= 32 && w <= 2048 && h <= 2048 => {}
        Some((w, h)) => {
            return Err(format!(
                "Неверный размер скина {}×{} — нужен PNG 64×64 или 64×32",
                w, h
            ))
        }
        None => {
            return Err(
                "Файл не является PNG-скином Minecraft (нужен корректный PNG 64×64 или 64×32)"
                    .to_string(),
            )
        }
    }

    let prev_state = load_skin_state().ok().flatten();
    let data_dir = appdata_dir()?.join("MinoLauncher").join("skin_data");
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let saved_png = data_dir.join("current.png");
    fs::write(&saved_png, bytes).map_err(|e| e.to_string())?;

    let preview = preview_url
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| data_url(bytes));

    let user = safe_name(username);
    let prev_user = prev_state
        .as_ref()
        .map(|s| s.applied_to.clone())
        .filter(|s| !s.trim().is_empty());

    let mc_dir = appdata_dir()?.join(".minecraft");
    write_csl_local_skin(&mc_dir, &user, &saved_png, prev_user.as_deref())?;
    // CustomSkinLoader must check our LocalSkin folder before any online skin site.
    let _ = ensure_csl_config(&mc_dir);

    let state = SkinState {
        name: name.to_string(),
        model: normalize_model(model),
        source: source.to_string(),
        preview_url: preview,
        png_url,
        png_path: saved_png.to_string_lossy().to_string(),
        applied_to: user,
        skin_id,
        csl_installed,
    };
    save_skin_state(&state)?;
    Ok(state)
}

/// Called right before launching the game: keeps CustomSkinLoader's LocalSkin in sync
/// with the currently applied launcher skin and username.
pub async fn prepare_skin_for_launch(client: &reqwest::Client, mc_dir: &Path, username: &str) {
    let Ok(Some(mut state)) = load_skin_state() else {
        return;
    };
    let png = PathBuf::from(&state.png_path);
    if !png.exists() || username.trim().is_empty() {
        return;
    }
    let user = safe_name(username);
    let prev = if state.applied_to.trim().is_empty() {
        None
    } else {
        Some(state.applied_to.clone())
    };
    let _ = write_csl_local_skin(mc_dir, &user, &png, prev.as_deref());
    // CSL reads this config when it first loads a player profile. By default the
    // LocalSkin entry is near the bottom of the list, so Mojang/TLauncher skins
    // would win for existing nicknames. Put LocalSkin first so the selected
    // launcher skin always has priority.
    let _ = ensure_csl_config(mc_dir);
    if state.applied_to != user {
        state.applied_to = user;
        let _ = save_skin_state(&state);
    }
    // Best effort: the game must still launch even if the mod cannot be downloaded right now.
    let _ = ensure_custom_skin_loader(client).await;
}

fn csl_local_entry() -> serde_json::Value {
    serde_json::json!({
        "name": "LocalSkin",
        "type": "Legacy",
        "checkPNG": false,
        "skin": "LocalSkin/skins/{USERNAME}.png",
        "model": "auto",
        "cape": "LocalSkin/capes/{USERNAME}.png",
        "elytra": "LocalSkin/elytras/{USERNAME}.png"
    })
}

fn default_csl_config() -> serde_json::Value {
    serde_json::json!({
        "version": "15.2",
        "buildNumber": 42,
        // LocalSkin goes first (priority); online sites are only a fallback for
        // nicknames without a local texture. Dead/slow public sites are omitted.
        "loadlist": [
            csl_local_entry(),
            { "name": "GameProfile", "type": "GameProfile" },
            {
                "name": "Mojang",
                "type": "MojangAPI",
                "apiRoot": "https://api.mojang.com/",
                "sessionRoot": "https://sessionserver.mojang.com/"
            }
        ],
        "enableTransparentSkin": true,
        "forceLoadAllTextures": true,
        "enableCape": true,
        "threadPoolSize": 8,
        "enableLogStdOut": false,
        "cacheExpiry": 30,
        "forceUpdateSkull": false,
        "enableLocalProfileCache": false,
        "enableCacheAutoClean": false,
        "forceDisableCache": false
    })
}

/// Ensure `CustomSkinLoader/CustomSkinLoader.json` exists and that its `LocalSkin`
/// entry is the first (highest priority) entry of the load list. Existing user
/// settings and other skin sites are preserved.
fn ensure_csl_config(mc_dir: &Path) -> Result<(), String> {
    let dir = mc_dir.join("CustomSkinLoader");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("CustomSkinLoader.json");

    let existing_raw = fs::read_to_string(&path).ok();
    let existing_cfg = existing_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .filter(|v| v.is_object());

    let mut config = existing_cfg.unwrap_or_else(default_csl_config);
    let obj = config
        .as_object_mut()
        .ok_or_else(|| "Некорректный конфиг CustomSkinLoader".to_string())?;

    if !obj.get("loadlist").map(|v| v.is_array()).unwrap_or(false) {
        obj.insert("loadlist".to_string(), serde_json::json!([]));
    }
    let list = obj
        .get_mut("loadlist")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| "Некорректный список загрузчиков CustomSkinLoader".to_string())?;

    let pos = list.iter().position(|item| {
        item.get("name")
            .and_then(|n| n.as_str())
            .map(|n| n.eq_ignore_ascii_case("LocalSkin"))
            .unwrap_or(false)
    });
    let entry = match pos {
        Some(i) => {
            let mut e = list.remove(i);
            if let Some(o) = e.as_object_mut() {
                o.insert("type".to_string(), serde_json::json!("Legacy"));
                o.insert(
                    "skin".to_string(),
                    serde_json::json!("LocalSkin/skins/{USERNAME}.png"),
                );
                o.insert(
                    "cape".to_string(),
                    serde_json::json!("LocalSkin/capes/{USERNAME}.png"),
                );
                o.insert(
                    "elytra".to_string(),
                    serde_json::json!("LocalSkin/elytras/{USERNAME}.png"),
                );
                o.insert("model".to_string(), serde_json::json!("auto"));
                if !o.contains_key("checkPNG") {
                    o.insert("checkPNG".to_string(), serde_json::json!(false));
                }
                e
            } else {
                csl_local_entry()
            }
        }
        None => csl_local_entry(),
    };
    list.insert(0, entry);
    // Public default list contains CloakPlus (a dead host that stalls profile
    // loading for ~10 seconds), so drop it when present.
    list.retain(|item| {
        !item
            .get("name")
            .and_then(|n| n.as_str())
            .map(|n| n.eq_ignore_ascii_case("CloakPlus"))
            .unwrap_or(false)
    });
    if list.len() == 1 {
        list.push(serde_json::json!({ "name": "GameProfile", "type": "GameProfile" }));
        list.push(serde_json::json!({
            "name": "Mojang",
            "type": "MojangAPI",
            "apiRoot": "https://api.mojang.com/",
            "sessionRoot": "https://sessionserver.mojang.com/"
        }));
    }

    let new_raw = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    let changed = existing_raw.as_deref() != Some(new_raw.as_str());
    if changed {
        fs::write(&path, new_raw).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn csl_mods_dir() -> Result<PathBuf, String> {
    Ok(appdata_dir()?.join(".minecraft").join("mods"))
}

/// Is a CustomSkinLoader jar already installed into `.minecraft/mods`?
pub fn has_custom_skin_loader() -> bool {
    let Ok(mods_dir) = csl_mods_dir() else {
        return false;
    };
    if let Ok(entries) = fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let big_enough = entry.metadata().map(|m| m.len() > 50_000).unwrap_or(false);
            if name.starts_with("customskinloader") && name.ends_with(".jar") && big_enough {
                return true;
            }
        }
    }
    false
}

/// Download the universal CustomSkinLoader mod from Modrinth if it is not installed yet.
async fn ensure_custom_skin_loader(client: &reqwest::Client) -> Result<bool, String> {
    if has_custom_skin_loader() {
        return Ok(true);
    }
    let mods_dir = csl_mods_dir()?;
    fs::create_dir_all(&mods_dir).map_err(|e| e.to_string())?;

    let api_url = format!(
        "https://api.modrinth.com/v2/project/{}/version",
        CSL_PROJECT_ID
    );
    let resp = client
        .get(&api_url)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("Modrinth API: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Не удалось получить список версий CustomSkinLoader: HTTP {}",
            resp.status()
        ));
    }
    let versions: Vec<CslVersion> = resp.json().await.map_err(|e| e.to_string())?;
    let picked = versions
        .iter()
        .find(|v| {
            !v.files.is_empty()
                && v.loaders
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case("fabric"))
        })
        .or_else(|| versions.iter().find(|v| !v.files.is_empty()))
        .ok_or_else(|| "Нет доступных версий CustomSkinLoader".to_string())?;
    let file = picked
        .files
        .iter()
        .find(|f| f.primary)
        .or_else(|| picked.files.first())
        .ok_or_else(|| "Файл CustomSkinLoader не найден".to_string())?;

    let dl = client
        .get(&file.url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("Не удалось скачать CustomSkinLoader: {e}"))?;
    if !dl.status().is_success() {
        return Err(format!(
            "Не удалось скачать CustomSkinLoader: HTTP {}",
            dl.status()
        ));
    }
    let bytes = dl
        .bytes()
        .await
        .map_err(|e| format!("Ошибка загрузки CustomSkinLoader: {e}"))?;
    if bytes.len() < 50_000 || !bytes.starts_with(b"PK") {
        return Err("Скачанный CustomSkinLoader повреждён".to_string());
    }
    let file_name = Path::new(&file.filename)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("CustomSkinLoader_Universal.jar")
        .to_string();
    fs::write(mods_dir.join(file_name), &bytes).map_err(|e| e.to_string())?;
    Ok(true)
}

fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for b in input.bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return Err("Некорректные base64-данные".to_string()),
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", encode_base64(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        let original = b"Minecraft skin test payload \x00\x01\x02";
        let encoded = encode_base64(original);
        let decoded = decode_base64(&encoded).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn rejects_non_png() {
        assert!(png_dimensions(b"not a png at all, definitely not a png file!\n").is_none());
    }

    #[test]
    fn csl_config_creates_with_local_skin_first() {
        let dir = std::env::temp_dir().join(format!("mino-csl-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        ensure_csl_config(&dir).unwrap();
        let raw = fs::read_to_string(dir.join("CustomSkinLoader").join("CustomSkinLoader.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let list = v["loadlist"].as_array().unwrap();
        assert_eq!(list[0]["name"], "LocalSkin");
        assert_eq!(list[0]["skin"], "LocalSkin/skins/{USERNAME}.png");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn csl_config_moves_local_skin_to_front_and_keeps_settings() {
        let dir = std::env::temp_dir().join(format!("mino-csl-test2-{}", std::process::id()));
        let base = dir.join("CustomSkinLoader");
        fs::create_dir_all(&base).unwrap();
        let cfg = serde_json::json!({
            "version": "15.2",
            "buildNumber": 42,
            "loadlist": [
                { "name": "Mojang", "type": "MojangAPI" },
                { "name": "LocalSkin", "type": "Legacy", "skin": "LocalSkin/skins/{USERNAME}.png", "model": "auto" },
                { "name": "CloakPlus", "type": "Legacy", "cape": "http://161.35.130.99/capes/{USERNAME}.png" },
                { "name": "MySite", "type": "CustomSkinAPI", "root": "https://example.com/" }
            ],
            "cacheExpiry": 99
        });
        fs::write(base.join("CustomSkinLoader.json"), serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

        ensure_csl_config(&dir).unwrap();
        let raw = fs::read_to_string(base.join("CustomSkinLoader.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let list = v["loadlist"].as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["name"], "LocalSkin");
        assert_eq!(list[1]["name"], "Mojang");
        assert_eq!(list[2]["name"], "MySite");
        assert_eq!(v["cacheExpiry"], 99);
        let _ = fs::remove_dir_all(&dir);
    }
}
