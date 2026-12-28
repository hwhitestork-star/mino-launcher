//! Runtime loader for `WebView2Loader.dll`.
//!
//! The DLL is embedded into the executable at compile time and extracted to
//! `%LOCALAPPDATA%\MinoLauncher\runtime\WebView2Loader.dll` on first use, so the
//! launcher ships as a single self-contained `.exe` (no side-by-side DLL).

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;

type Hmodule = *mut c_void;
type Farproc = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> Hmodule;
    fn GetProcAddress(h_module: Hmodule, lp_proc_name: *const u8) -> Farproc;
}

const LOADER_DLL: &[u8] = include_bytes!("../x64/WebView2Loader.dll");
const LOADER_DLL_NAME: &str = "WebView2Loader.dll";

static MODULE: OnceLock<usize> = OnceLock::new();

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn module() -> Hmodule {
    let m = *MODULE.get_or_init(|| unsafe { load_module() } as usize);
    m as Hmodule
}

fn extraction_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .or_else(|| std::env::var_os("TEMP"))?;
    Some(
        PathBuf::from(base)
            .join("MinoLauncher")
            .join("runtime")
            .join(LOADER_DLL_NAME),
    )
}

fn extract_dll() -> Option<PathBuf> {
    let path = extraction_path()?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let up_to_date = match std::fs::metadata(&path) {
        Ok(m) => m.len() as usize == LOADER_DLL.len(),
        Err(_) => false,
    };
    if !up_to_date {
        let tmp = path.with_extension("dll.tmp");
        if std::fs::write(&tmp, LOADER_DLL).is_ok() {
            // Windows refuses to rename over an existing file only if locked;
            // fall back to the existing copy in that case.
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

unsafe fn load_module() -> Hmodule {
    // 1. Extracted copy of the embedded loader.
    if let Some(path) = extract_dll() {
        let w = wide(path.as_os_str());
        let h = LoadLibraryW(w.as_ptr());
        if !h.is_null() {
            return h;
        }
    }
    // 2. Fallback: a copy next to the exe or somewhere on PATH.
    let name = wide(OsStr::new(LOADER_DLL_NAME));
    LoadLibraryW(name.as_ptr())
}

pub(crate) fn proc(name: &'static str) -> *const c_void {
    let module = module();
    if module.is_null() {
        return std::ptr::null();
    }
    let mut cname = Vec::with_capacity(name.len() + 1);
    cname.extend_from_slice(name.as_bytes());
    cname.push(0);
    unsafe { GetProcAddress(module, cname.as_ptr()) as *const c_void }
}
