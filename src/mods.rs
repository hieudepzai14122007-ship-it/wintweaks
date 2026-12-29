//! User mods: `mods\*.rs` (compiled with rustc on demand) and `mods\*.exe`, one process each.
use std::collections::{BTreeSet, HashMap};
use std::cell::{Cell, RefCell};
use std::mem::zeroed;
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::null;
use std::{fs, io};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

thread_local! {
    static JOB: Cell<HANDLE> = const { Cell::new(std::ptr::null_mut()) };
    static RUNNING: RefCell<HashMap<String, Child>> = RefCell::new(HashMap::new());
}

fn home() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

pub fn dir() -> PathBuf {
    let d = home().join("mods");
    let _ = fs::create_dir_all(&d);
    d
}

/// Names of everything switched on; None on the first run.
pub fn load_enabled() -> Option<BTreeSet<String>> {
    let text = fs::read_to_string(home().join("enabled.txt")).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

pub fn save_enabled(on: &BTreeSet<String>) -> io::Result<()> {
    fs::write(home().join("enabled.txt"), on.iter().map(|n| format!("{n}\r\n")).collect::<String>())
}

/// File names of the mods in the folder.
pub fn list() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir()).into_iter().flatten().flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| { let n = n.to_ascii_lowercase(); n.ends_with(".rs") || n.ends_with(".exe") })
        .collect();
    v.sort();
    v
}

fn needs_build(src: &Path, exe: &Path) -> bool {
    let time = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    match (time(src), time(exe)) {
        (Some(s), Some(e)) => s > e,
        _ => true,
    }
}

// ponytail: compiles on the UI thread, so hotkeys pause for a second or two; use a thread if mods get big
fn build(src: &Path) -> Result<PathBuf, String> {
    let out = dir().join("build");
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let exe = out.join(src.file_name().unwrap_or_default()).with_extension("exe");
    if needs_build(src, &exe) {
        let r = Command::new("rustc")
            .args(["--edition", "2021", "--crate-name", "wintweaks_mod", "-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols", "-o"])
            .arg(&exe).arg(src).creation_flags(CREATE_NO_WINDOW).output()
            .map_err(|e| format!("Couldn't run rustc (is Rust installed?): {e}"))?;
        if !r.status.success() {
            return Err(String::from_utf8_lossy(&r.stderr).chars().take(1500).collect());
        }
    }
    Ok(exe)
}

/// Mods end with WinTweaks even if it crashes. Programs that a mod launches are left alone.
unsafe fn job() -> HANDLE {
    if JOB.get().is_null() {
        let j = CreateJobObjectW(null(), null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        SetInformationJobObject(j, JobObjectExtendedLimitInformation, &info as *const _ as _, size_of_val(&info) as u32);
        JOB.set(j);
    }
    JOB.get()
}

pub fn start(name: &str) -> Result<(), String> {
    stop(name);
    let path = dir().join(name);
    let exe = if name.to_ascii_lowercase().ends_with(".rs") { build(&path)? } else { path };
    let child = Command::new(exe).current_dir(dir()).creation_flags(CREATE_NO_WINDOW).spawn().map_err(|e| e.to_string())?;
    unsafe { AssignProcessToJobObject(job(), child.as_raw_handle() as HANDLE); }
    RUNNING.with_borrow_mut(|r| r.insert(name.into(), child));
    Ok(())
}

// ponytail: mods are killed outright; post WM_CLOSE first if one ever needs to clean up
pub fn stop(name: &str) {
    if let Some(mut c) = RUNNING.with_borrow_mut(|r| r.remove(name)) {
        let _ = c.kill();
        let _ = c.wait();
    }
}

pub fn is_running(name: &str) -> bool {
    RUNNING.with_borrow_mut(|r| r.get_mut(name).is_some_and(|c| matches!(c.try_wait(), Ok(None))))
}

/// Create a new example mod and return its path.
pub fn create() -> io::Result<PathBuf> {
    let path = (1..).map(|n| dir().join(format!("my-mod-{n}.rs"))).find(|p| !p.exists()).unwrap();
    fs::write(&path, include_str!("template.rs"))?;
    Ok(path)
}
