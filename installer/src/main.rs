#![windows_subsystem = "windows"]

//! Mino custom installer / uninstaller.
//!
//! Install mode (default): branded wizard that copies the embedded launcher
//! into a per-user folder, creates shortcuts, registers an uninstall entry,
//! optionally adds Windows Defender exclusions (elevated only for that step)
//! and launches Mino.
//!
//! Uninstall mode (`--uninstall`): shows a confirmation window, then copies
//! itself to `%TEMP%` and lets the copy remove files, shortcuts, registry
//! entries and (optionally) exclusions and user data.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State};

const APP_VERSION: &str = env!("MINO_VERSION");
const PAYLOAD_ZIP: &[u8] = include_bytes!(env!("MINO_PAYLOAD_ZIP"));

const EXE_NAME: &str = "Mino.exe";
const UNINSTALLER_NAME: &str = "uninstall.exe";
const SHORTCUT_NAME: &str = "Mino.lnk";
const UNINSTALL_REG_PS: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Mino";
const DISPLAY_NAME: &str = "Mino — Minecraft Launcher";
const PUBLISHER: &str = "Hevik";

static PS_COUNTER: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\Default\\AppData\\Local"))
}

fn roaming_appdata() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\Default\\AppData\\Roaming"))
}

fn default_install_dir() -> PathBuf {
    local_appdata().join("Programs").join("Mino")
}

fn updates_dir() -> PathBuf {
    roaming_appdata().join("MinoLauncher").join("updates")
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Validates a user-chosen installation directory.
fn validate_dir(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Укажите полный путь к папке (например, C:\\Users\\Имя\\AppData\\Local\\Programs\\Mino).".to_string());
    }
    if path.file_name().is_none() || path.parent().is_none() {
        return Err("Нельзя установить Mino в корень диска — выберите папку.".to_string());
    }
    let lower = path.to_string_lossy().to_lowercase();
    let win_dir = std::env::var("WINDIR")
        .unwrap_or_else(|_| "C:\\Windows".to_string())
        .to_lowercase();
    if lower == win_dir || lower.starts_with(&format!("{}\\", win_dir)) {
        return Err("Нельзя установить Mino в системную папку Windows.".to_string());
    }
    Ok(())
}

/// True when `dir` is a plausible Mino installation folder that is safe to delete.
fn is_safe_to_delete(dir: &Path) -> bool {
    if !dir.is_absolute() || dir.file_name().is_none() || dir.parent().is_none() {
        return false;
    }
    let norm = dir.to_string_lossy().to_lowercase();
    let forbidden = [
        local_appdata(),
        roaming_appdata(),
        local_appdata().join("Programs"),
        PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()),
        PathBuf::from(std::env::var("WINDIR").unwrap_or_default()),
        PathBuf::from(std::env::var("ProgramFiles").unwrap_or_default()),
    ];
    for f in forbidden {
        let s = f.to_string_lossy().to_lowercase();
        if !s.is_empty() && norm == s {
            return false;
        }
    }
    dir.join(UNINSTALLER_NAME).is_file() || dir.join(EXE_NAME).is_file()
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn write_ps_file(script: &str) -> Result<PathBuf, String> {
    let n = PS_COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("mino-setup-{}-{}.ps1", std::process::id(), n));
    // UTF-8 with BOM so Windows PowerShell 5.1 reads Cyrillic strings correctly.
    let mut bytes = Vec::with_capacity(script.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(script.as_bytes());
    fs::write(&path, bytes).map_err(|e| format!("Не удалось создать временный файл: {}", e))?;
    Ok(path)
}

/// Runs a PowerShell script in a hidden window, returns `(exit_code, output)`.
fn run_ps(script: &str) -> Result<(i32, String), String> {
    let path = write_ps_file(script)?;
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&path);
    hide_window(&mut cmd);
    let out = cmd.output();
    let _ = fs::remove_file(&path);
    let out = out.map_err(|e| format!("Не удалось запустить PowerShell: {}", e))?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.stderr.is_empty() {
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    Ok((out.status.code().unwrap_or(-1), text))
}

/// Runs a PowerShell script elevated (one UAC prompt). Returns `Err` if the
/// user cancels the UAC prompt or the script fails.
fn run_ps_elevated(script: &str) -> Result<(), String> {
    let path = write_ps_file(script)?;
    let wrapper = format!(
        "$ErrorActionPreference='Stop'; try {{ $p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File', {}); exit $p.ExitCode }} catch {{ exit 1223 }}",
        ps_quote(&path.to_string_lossy())
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &wrapper]);
    hide_window(&mut cmd);
    let out = cmd.output();
    let _ = fs::remove_file(&path);
    let out = out.map_err(|e| format!("Не удалось запросить права администратора: {}", e))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(1223) => Err("запрос прав администратора отменён".to_string()),
        Some(code) => Err(format!("команда завершилась с кодом {}", code)),
        None => Err("команда прервана".to_string()),
    }
}

/// True while a process named `Mino` (the launcher) is running.
fn is_app_running() -> bool {
    let script = "if (Get-Process -Name 'Mino' -ErrorAction SilentlyContinue) { exit 10 } else { exit 0 }";
    matches!(run_ps(script), Ok((10, _)))
}

/// Reads `InstallLocation` and `DisplayVersion` of the uninstall registry entry.
fn read_registry() -> (Option<PathBuf>, Option<String>) {
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n$p = Get-ItemProperty -Path {} -ErrorAction SilentlyContinue\nif ($p) {{ [Console]::OutputEncoding = [Text.Encoding]::UTF8; Write-Output ('DIR=' + $p.InstallLocation); Write-Output ('VER=' + $p.DisplayVersion) }}\n",
        ps_quote(UNINSTALL_REG_PS)
    );
    let Ok((0, text)) = run_ps(&script) else {
        return (None, None);
    };
    let mut dir = None;
    let mut ver = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("DIR=") {
            let v = v.trim();
            if !v.is_empty() {
                dir = Some(PathBuf::from(v));
            }
        } else if let Some(v) = line.strip_prefix("VER=") {
            let v = v.trim();
            if !v.is_empty() {
                ver = Some(v.to_string());
            }
        }
    }
    (dir, ver)
}

/// Decompresses the embedded launcher payload into `target`.
fn extract_payload(target: &Path) -> Result<u64, String> {
    let reader = Cursor::new(PAYLOAD_ZIP);
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
    let mut entry = archive.by_name(EXE_NAME).map_err(|e| e.to_string())?;
    let size = entry.size();
    let mut out = fs::File::create(target).map_err(|e| e.to_string())?;
    std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    out.sync_all().map_err(|e| e.to_string())?;
    Ok(size)
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

struct SetupState {
    busy: AtomicBool,
    mode: String,
    uninstall_dir: Mutex<Option<PathBuf>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetupInfo {
    version: String,
    mode: String,
    install_dir: String,
    installed: bool,
    installed_version: String,
    app_running: bool,
    data_exists: bool,
}

#[tauri::command]
fn setup_info(state: State<'_, SetupState>) -> SetupInfo {
    let (reg_dir, reg_ver) = read_registry();
    let app_running = is_app_running();
    let data_exists = roaming_appdata().join("MinoLauncher").exists()
        || roaming_appdata().join(".minecraft").exists();
    if state.mode == "uninstall" {
        let dir = state.uninstall_dir.lock().unwrap().clone();
        let installed = dir.is_some();
        SetupInfo {
            version: APP_VERSION.to_string(),
            mode: "uninstall".to_string(),
            install_dir: dir
                .map(|d| d.to_string_lossy().to_string())
                .unwrap_or_default(),
            installed,
            installed_version: reg_ver.unwrap_or_default(),
            app_running,
            data_exists,
        }
    } else {
        let target = reg_dir.unwrap_or_else(default_install_dir);
        let installed = target.join(EXE_NAME).is_file();
        let installed_version = if installed {
            reg_ver.unwrap_or_default()
        } else {
            String::new()
        };
        SetupInfo {
            version: APP_VERSION.to_string(),
            mode: "install".to_string(),
            install_dir: target.to_string_lossy().to_string(),
            installed,
            installed_version,
            app_running,
            data_exists,
        }
    }
}

#[tauri::command]
async fn pick_folder(current: String, title: Option<String>) -> Result<Option<String>, String> {
    let res = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = rfd::FileDialog::new();
        if let Some(t) = title {
            dialog = dialog.set_title(t);
        }
        let cur = PathBuf::from(current.trim());
        if cur.is_dir() {
            dialog = dialog.set_directory(&cur);
        }
        dialog.pick_folder().map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(res)
}

// ---------------------------------------------------------------------------
// Install
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StepInfo {
    label: String,
    state: String,
    detail: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    percent: u8,
    steps: Vec<StepInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallOptions {
    install_dir: String,
    #[serde(default = "default_true")]
    desktop_shortcut: bool,
    #[serde(default = "default_true")]
    start_menu_shortcut: bool,
    #[serde(default = "default_true")]
    defender_exclusion: bool,
    #[serde(default = "default_true")]
    launch_after: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallOutcome {
    install_dir: String,
    launched: bool,
    exclusion_added: bool,
    exclusion_skipped: bool,
    shortcuts: Vec<String>,
    warnings: Vec<String>,
}

struct Progress<'a> {
    app: &'a AppHandle,
    steps: Vec<StepInfo>,
    percent: u8,
}

impl<'a> Progress<'a> {
    fn new(app: &'a AppHandle) -> Self {
        Self {
            app,
            steps: Vec::new(),
            percent: 0,
        }
    }

    fn emit(&self) {
        let _ = self.app.emit(
            "install-progress",
            ProgressEvent {
                percent: self.percent,
                steps: self.steps.clone(),
            },
        );
    }

    fn start(&mut self, label: &str, percent: u8) -> usize {
        self.percent = percent;
        self.steps.push(StepInfo {
            label: label.to_string(),
            state: "running".to_string(),
            detail: String::new(),
        });
        self.emit();
        self.steps.len() - 1
    }

    fn finish(&mut self, idx: usize, state: &str, detail: impl Into<String>, percent: Option<u8>) {
        if let Some(step) = self.steps.get_mut(idx) {
            step.state = state.to_string();
            step.detail = detail.into();
        }
        if let Some(p) = percent {
            self.percent = p;
        }
        self.emit();
    }
}

#[tauri::command]
async fn install(
    app: AppHandle,
    state: State<'_, SetupState>,
    options: InstallOptions,
) -> Result<InstallOutcome, String> {
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("Установка уже выполняется".to_string());
    }
    let result = install_inner(&app, &options);
    if result.is_err() {
        state.busy.store(false, Ordering::SeqCst);
    }
    result
}

fn install_inner(app: &AppHandle, options: &InstallOptions) -> Result<InstallOutcome, String> {
    let raw = options.install_dir.trim();
    if raw.is_empty() {
        return Err("Укажите папку установки.".to_string());
    }
    let dir = PathBuf::from(raw);
    validate_dir(&dir)?;
    if is_app_running() {
        return Err("Mino сейчас запущен. Закройте лаунчер и повторите установку.".to_string());
    }

    let exe_path = dir.join(EXE_NAME);
    let mut warnings: Vec<String> = Vec::new();
    let mut shortcuts: Vec<String> = Vec::new();
    let mut exclusion_added = false;
    let mut exclusion_skipped = false;
    let mut progress = Progress::new(app);

    // Step 1: Defender exclusions. Runs before Mino.exe is written so that
    // Defender's real-time protection cannot quarantine the fresh copy.
    if options.defender_exclusion {
        let idx = progress.start("Исключение в Защитник Windows", 6);
        let setup_exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut paths = vec![
            dir.to_string_lossy().to_string(),
            updates_dir().to_string_lossy().to_string(),
        ];
        if !setup_exe.is_empty() {
            paths.push(setup_exe);
        }
        let mut script = String::from("$ErrorActionPreference = 'Stop'\n");
        for p in &paths {
            script.push_str(&format!(
                "Add-MpPreference -ExclusionPath {} -ErrorAction Stop\n",
                ps_quote(p)
            ));
        }
        match run_ps_elevated(&script) {
            Ok(()) => {
                exclusion_added = true;
                progress.finish(idx, "ok", "Mino защищён от ложных срабатываний", Some(12));
            }
            Err(e) => {
                exclusion_skipped = true;
                warnings.push(format!(
                    "Исключение в Защитник Windows не добавлено ({}). Если лаунчер пропадёт, добавьте папку {} в исключения вручную: Безопасность Windows → Защита от вирусов и угроз → Исключения.",
                    e,
                    dir.display()
                ));
                progress.finish(idx, "warn", format!("Пропущено: {}", e), Some(12));
            }
        }
    }

    // Step 2: copy Mino.exe (from the embedded payload) and the uninstaller.
    let copy_idx = progress.start("Копирование файлов", 18);
    if let Err(e) = fs::create_dir_all(&dir) {
        let msg = format!("Не удалось создать папку {}: {}", dir.display(), e);
        progress.finish(copy_idx, "error", msg.clone(), None);
        return Err(msg);
    }
    if exe_path.exists() {
        if let Err(e) = fs::remove_file(&exe_path) {
            let msg = format!(
                "Не удалось заменить Mino.exe (возможно, лаунчер ещё запущен): {}",
                e
            );
            progress.finish(copy_idx, "error", msg.clone(), None);
            return Err(msg);
        }
    }
    let expected_size = match extract_payload(&exe_path) {
        Ok(n) => n,
        Err(e) => {
            let msg = format!("Не удалось распаковать Mino.exe: {}", e);
            progress.finish(copy_idx, "error", msg.clone(), None);
            return Err(msg);
        }
    };
    std::thread::sleep(Duration::from_millis(250));
    let copied_ok = fs::metadata(&exe_path)
        .map(|m| m.len() == expected_size && expected_size > 0)
        .unwrap_or(false);
    if !copied_ok {
        let msg = "Файл Mino.exe пропал сразу после копирования — похоже, его удалил Защитник Windows. Включите «Добавить исключение в Защитник Windows» и повторите установку.".to_string();
        progress.finish(copy_idx, "error", msg.clone(), None);
        return Err(msg);
    }
    if let Ok(me) = std::env::current_exe() {
        let uninst = dir.join(UNINSTALLER_NAME);
        let same = me
            .canonicalize()
            .ok()
            .zip(uninst.canonicalize().ok())
            .map(|(a, b)| a == b)
            .unwrap_or(false);
        if !same {
            let _ = fs::remove_file(&uninst);
            if let Err(e) = fs::copy(&me, &uninst) {
                warnings.push(format!("Не удалось скопировать деинсталлятор: {}", e));
            }
        }
    }
    progress.finish(
        copy_idx,
        "ok",
        format!("Mino.exe ({:.1} МБ) и деинсталлятор", expected_size as f64 / 1_048_576.0),
        Some(48),
    );

    // Step 3: shortcuts.
    if options.desktop_shortcut || options.start_menu_shortcut {
        let idx = progress.start("Создание ярлыков", 56);
        let target = ps_quote(&exe_path.to_string_lossy());
        let work = ps_quote(&dir.to_string_lossy());
        let name = ps_quote(SHORTCUT_NAME);
        let desc = ps_quote("Mino - Minecraft Launcher");
        let mut script = format!(
            "$ErrorActionPreference = 'Stop'\n$ws = New-Object -ComObject WScript.Shell\n$target = {}\n$work = {}\n$icon = $target + ',0'\n",
            target, work
        );
        if options.desktop_shortcut {
            script.push_str(&format!(
                "$lnk = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) {}))\n$lnk.TargetPath = $target\n$lnk.WorkingDirectory = $work\n$lnk.IconLocation = $icon\n$lnk.Description = {}\n$lnk.Save()\n",
                name, desc
            ));
        }
        if options.start_menu_shortcut {
            script.push_str(&format!(
                "$lnk = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Programs')) {}))\n$lnk.TargetPath = $target\n$lnk.WorkingDirectory = $work\n$lnk.IconLocation = $icon\n$lnk.Description = {}\n$lnk.Save()\n",
                name, desc
            ));
        }
        match run_ps(&script) {
            Ok((0, _)) => {
                if options.desktop_shortcut {
                    shortcuts.push("Рабочий стол".to_string());
                }
                if options.start_menu_shortcut {
                    shortcuts.push("Меню «Пуск»".to_string());
                }
                let detail = format!("Созданы: {}", shortcuts.join(", "));
                progress.finish(idx, "ok", detail, Some(68));
            }
            Ok((code, out)) => {
                let msg = format!(
                    "Не удалось создать ярлыки (код {}): {}",
                    code,
                    out.trim().chars().take(160).collect::<String>()
                );
                warnings.push(msg.clone());
                progress.finish(idx, "warn", msg, Some(68));
            }
            Err(e) => {
                warnings.push(format!("Не удалось создать ярлыки: {}", e));
                progress.finish(idx, "warn", e, Some(68));
            }
        }
    }

    // Step 4: uninstall registry entry (HKCU, visible in "Установленные приложения").
    let reg_idx = progress.start("Запись в реестр", 76);
    let uninst_path = dir.join(UNINSTALLER_NAME);
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
$key = {key}\n\
New-Item -Path $key -Force | Out-Null\n\
$dir = {dir}\n\
$exe = Join-Path $dir {exe}\n\
Set-ItemProperty -Path $key -Name 'DisplayName' -Value {display}\n\
Set-ItemProperty -Path $key -Name 'DisplayVersion' -Value {ver}\n\
Set-ItemProperty -Path $key -Name 'Publisher' -Value {publisher}\n\
Set-ItemProperty -Path $key -Name 'InstallLocation' -Value $dir\n\
Set-ItemProperty -Path $key -Name 'DisplayIcon' -Value ($exe + ',0')\n\
Set-ItemProperty -Path $key -Name 'UninstallString' -Value ('\"' + {uninst} + '\" --uninstall')\n\
Set-ItemProperty -Path $key -Name 'QuietUninstallString' -Value ('\"' + {uninst} + '\" --uninstall --quiet')\n\
Set-ItemProperty -Path $key -Name 'InstallDate' -Value ([DateTime]::Now.ToString('yyyyMMdd'))\n\
$size = [int]((Get-ChildItem -LiteralPath $dir -File | Measure-Object -Property Length -Sum).Sum / 1KB)\n\
New-ItemProperty -Path $key -Name 'EstimatedSize' -Value $size -PropertyType DWord -Force | Out-Null\n\
New-ItemProperty -Path $key -Name 'NoModify' -Value 1 -PropertyType DWord -Force | Out-Null\n\
New-ItemProperty -Path $key -Name 'NoRepair' -Value 1 -PropertyType DWord -Force | Out-Null\n",
        key = ps_quote(UNINSTALL_REG_PS),
        dir = ps_quote(&dir.to_string_lossy()),
        exe = ps_quote(EXE_NAME),
        display = ps_quote(DISPLAY_NAME),
        ver = ps_quote(APP_VERSION),
        publisher = ps_quote(PUBLISHER),
        uninst = ps_quote(&uninst_path.to_string_lossy()),
    );
    match run_ps(&script) {
        Ok((0, _)) => {
            progress.finish(reg_idx, "ok", "Mino появится в «Установленных приложениях»", Some(86));
        }
        Ok((code, out)) => {
            let msg = format!(
                "Не удалось добавить Mino в список установленных программ (код {}): {}",
                code,
                out.trim().chars().take(120).collect::<String>()
            );
            warnings.push(msg.clone());
            progress.finish(reg_idx, "warn", msg, Some(86));
        }
        Err(e) => {
            warnings.push(format!("Не удалось записать данные в реестр: {}", e));
            progress.finish(reg_idx, "warn", e, Some(86));
        }
    }

    // Step 5: launch the installed launcher.
    let mut launched = false;
    if options.launch_after {
        let idx = progress.start("Запуск Mino", 94);
        let mut cmd = Command::new(&exe_path);
        cmd.current_dir(&dir);
        match cmd.spawn() {
            Ok(_) => {
                launched = true;
                progress.finish(idx, "ok", "Mino запущен", Some(100));
            }
            Err(e) => {
                warnings.push(format!("Не удалось запустить Mino: {}", e));
                progress.finish(idx, "warn", format!("Не удалось запустить: {}", e), Some(100));
            }
        }
    } else {
        progress.percent = 100;
        progress.emit();
    }

    Ok(InstallOutcome {
        install_dir: dir.to_string_lossy().to_string(),
        launched,
        exclusion_added,
        exclusion_skipped,
        shortcuts,
        warnings,
    })
}

#[tauri::command]
fn launch_app(install_dir: String) -> Result<(), String> {
    let dir = PathBuf::from(install_dir);
    let exe = dir.join(EXE_NAME);
    if !exe.is_file() {
        return Err("Mino.exe не найден — возможно, его удалил Защитник Windows.".to_string());
    }
    let mut cmd = Command::new(&exe);
    cmd.current_dir(&dir);
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Не удалось запустить Mino: {}", e))
}

// ---------------------------------------------------------------------------
// Uninstall
// ---------------------------------------------------------------------------

#[tauri::command]
fn uninstall_start(
    app: AppHandle,
    state: State<'_, SetupState>,
    remove_data: Option<bool>,
    remove_exclusions: Option<bool>,
) -> Result<(), String> {
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("Удаление уже выполняется".to_string());
    }
    let res: Result<(), String> = (|| {
        if is_app_running() {
            return Err("Mino сейчас запущен. Закройте лаунчер и повторите удаление.".to_string());
        }
        let dir = state
            .uninstall_dir
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "Mino не найден на этом компьютере.".to_string())?;
        if !is_safe_to_delete(&dir) {
            return Err("Папка установки Mino не найдена или уже удалена.".to_string());
        }
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let temp = std::env::temp_dir().join(format!("MinoUninstall-{}.exe", std::process::id()));
        let _ = fs::remove_file(&temp);
        fs::copy(&me, &temp).map_err(|e| format!("Не удалось подготовить удаление: {}", e))?;
        let mut cmd = Command::new(&temp);
        // Run from %TEMP% so the worker's working directory never locks the
        // installation folder (Windows refuses to delete the current directory).
        cmd.current_dir(std::env::temp_dir())
            .arg("--uninstall-worker")
            .arg(std::process::id().to_string())
            .arg(&dir)
            .arg(if remove_data.unwrap_or(false) { "1" } else { "0" })
            .arg(if remove_exclusions.unwrap_or(false) { "1" } else { "0" });
        hide_window(&mut cmd);
        cmd.spawn().map_err(|e| format!("Не удалось запустить удаление: {}", e))?;
        let app2 = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(800));
            app2.exit(0);
        });
        Ok(())
    })();
    if res.is_err() {
        state.busy.store(false, Ordering::SeqCst);
    }
    res
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
        fn GetExitCodeProcess(h_process: *mut c_void, lp_exit_code: *mut u32) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(0x1000, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code == 259
    }
}

#[cfg(not(windows))]
fn process_alive(_pid: u32) -> bool {
    false
}

fn schedule_self_delete() {
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    let bat = std::env::temp_dir().join(format!("mino-cleanup-{}.bat", std::process::id()));
    let content = format!(
        "@echo off\r\nping -n 4 127.0.0.1 >nul\r\ndel /f /q \"{}\"\r\ndel /f /q \"%~f0\"\r\n",
        me.display()
    );
    if fs::write(&bat, content).is_ok() {
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/C").arg(&bat);
        hide_window(&mut cmd);
        let _ = cmd.spawn();
    }
}

fn uninstall_worker(args: &[String], pos: usize) -> i32 {
    let parent_pid: u32 = args.get(pos + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let dir = PathBuf::from(args.get(pos + 2).cloned().unwrap_or_default());
    let remove_data = args.get(pos + 3).map(|s| s == "1").unwrap_or(false);
    let remove_exclusions = args.get(pos + 4).map(|s| s == "1").unwrap_or(false);
    let log_path = std::env::temp_dir().join("mino-uninstall.log");
    let log = |msg: &str| {
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&log_path) {
            let _ = writeln!(f, "[{}] {}", unix_now(), msg);
        }
    };
    log(&format!(
        "start parent={} dir={} remove_data={} remove_excl={}",
        parent_pid,
        dir.display(),
        remove_data,
        remove_exclusions
    ));

    // Wait for the uninstaller GUI process to exit.
    for _ in 0..150 {
        if !process_alive(parent_pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(400));

    // Shortcuts + uninstall registry entry.
    let cleanup_script = "\
$ErrorActionPreference = 'SilentlyContinue'
$ws = New-Object -ComObject WScript.Shell
$d = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Mino.lnk'
Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue
$s = Join-Path ([Environment]::GetFolderPath('Programs')) 'Mino.lnk'
Remove-Item -LiteralPath $s -Force -ErrorAction SilentlyContinue
Remove-Item -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Mino' -Recurse -Force -ErrorAction SilentlyContinue
";
    let _ = run_ps(cleanup_script);
    log("shortcuts and registry cleaned");

    // Defender exclusions (needs elevation; one UAC prompt, non-fatal if cancelled).
    if remove_exclusions {
        let mut script = String::from("$ErrorActionPreference = 'SilentlyContinue'\n");
        for p in [
            dir.to_string_lossy().to_string(),
            updates_dir().to_string_lossy().to_string(),
        ] {
            script.push_str(&format!(
                "Remove-MpPreference -ExclusionPath {} -ErrorAction SilentlyContinue\n",
                ps_quote(&p)
            ));
        }
        match run_ps_elevated(&script) {
            Ok(()) => log("defender exclusions removed"),
            Err(e) => log(&format!("defender exclusions not removed: {}", e)),
        }
    }

    if is_safe_to_delete(&dir) {
        for attempt in 0..10 {
            if !dir.exists() {
                break;
            }
            match fs::remove_dir_all(&dir) {
                Ok(()) => break,
                Err(e) => {
                    log(&format!("remove install dir attempt {} failed: {}", attempt + 1, e));
                    std::thread::sleep(Duration::from_millis(350));
                }
            }
        }
    } else {
        log("install dir failed safety check; files left in place");
    }
    log(&format!("install dir exists={}", dir.exists()));

    if remove_data {
        for d in [
            roaming_appdata().join("MinoLauncher"),
            roaming_appdata().join(".minecraft"),
        ] {
            for attempt in 0..10 {
                if !d.exists() {
                    break;
                }
                match fs::remove_dir_all(&d) {
                    Ok(()) => break,
                    Err(e) => {
                        log(&format!("remove data {} attempt {} failed: {}", d.display(), attempt + 1, e));
                        std::thread::sleep(Duration::from_millis(350));
                    }
                }
            }
            log(&format!("data {} exists={}", d.display(), d.exists()));
        }
    }

    schedule_self_delete();
    0
}

fn resolve_uninstall_dir() -> Option<PathBuf> {
    if let Ok(me) = std::env::current_exe() {
        if let Some(parent) = me.parent() {
            let is_uninstaller = me
                .file_name()
                .map(|n| n.to_string_lossy().eq_ignore_ascii_case(UNINSTALLER_NAME))
                .unwrap_or(false);
            if parent.join(EXE_NAME).is_file()
                || (is_uninstaller && parent.join(UNINSTALLER_NAME).is_file())
            {
                return Some(parent.to_path_buf());
            }
        }
    }
    read_registry()
        .0
        .filter(|d| d.exists() || d.join(UNINSTALLER_NAME).is_file() || d.join(EXE_NAME).is_file())
}

fn quiet_uninstall() -> i32 {
    if is_app_running() {
        return 1;
    }
    let dir = resolve_uninstall_dir().or_else(|| read_registry().0);
    let Some(dir) = dir else { return 1; };
    if !is_safe_to_delete(&dir) {
        return 1;
    }
    let Ok(me) = std::env::current_exe() else { return 1; };
    let temp = std::env::temp_dir().join(format!("MinoUninstall-{}.exe", std::process::id()));
    let _ = fs::remove_file(&temp);
    if fs::copy(&me, &temp).is_err() {
        return 1;
    }
    let mut cmd = Command::new(&temp);
    cmd.current_dir(std::env::temp_dir())
        .arg("--uninstall-worker")
        .arg(std::process::id().to_string())
        .arg(&dir)
        .arg("0")
        .arg("0");
    hide_window(&mut cmd);
    if cmd.spawn().is_err() {
        return 1;
    }
    0
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--uninstall-worker") {
        std::process::exit(uninstall_worker(&args, pos));
    }
    let uninstall_mode = args.iter().any(|a| a == "--uninstall");
    if uninstall_mode && args.iter().any(|a| a == "--quiet") {
        std::process::exit(quiet_uninstall());
    }
    let uninstall_dir = if uninstall_mode { resolve_uninstall_dir() } else { None };
    let state = SetupState {
        busy: AtomicBool::new(false),
        mode: if uninstall_mode { "uninstall".to_string() } else { "install".to_string() },
        uninstall_dir: Mutex::new(uninstall_dir),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            setup_info,
            pick_folder,
            install,
            launch_app,
            uninstall_start
        ])
        .run(tauri::generate_context!())
        .expect("error while running Mino setup");
}
