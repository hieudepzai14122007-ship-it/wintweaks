//! Standalone replacement for three Windhawk mods. No injection, no polling while idle.
//!   Alt+Q        kill the foreground app (force-kill-active-window)
//!   Alt+Shift+T  Task Manager            (taskmgr-terminal-hotkeys)
//!   Ctrl+Alt+T   Windows Terminal        (taskmgr-terminal-hotkeys)
//!   Alt+Esc      show the taskbar briefly (taskbar-auto-hide-keyboard-only, mode=never)
//!   Alt+`        toggle the taskbar permanently
//! The tray icon switches these on and off, along with your own mods (see mods.rs).
//! `wintweaks --quit` stops the running copy and gives the taskbar back.
#![windows_subsystem = "windows"]

mod mods;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::os::windows::ffi::OsStrExt;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::core::{w, PCWSTR};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Accessibility::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// ---- settings ----
const HOTKEYS: [(&str, i32, u32, u16, &str); 5] = [
    (KILL, HK_KILL, MOD_ALT, b'Q' as u16, "Alt+Q"),
    (LAUNCH, HK_TASKMGR, MOD_ALT | MOD_SHIFT, b'T' as u16, "Alt+Shift+T"),
    (LAUNCH, HK_TERMINAL, MOD_CONTROL | MOD_ALT, b'T' as u16, "Ctrl+Alt+T"),
    (TASKBAR, HK_PEEK, MOD_ALT, VK_ESCAPE, "Alt+Esc"),
    (TASKBAR, HK_PIN, MOD_ALT, VK_OEM_3, "Alt+`"),
];
/// Built-in tweaks: name in enabled.txt, label in the menu.
const BUILTIN: [(&str, &str); 3] = [
    (KILL, "Force kill (Alt+Q)"),
    (LAUNCH, "Task Manager and Terminal hotkeys"),
    (TASKBAR, "Hide taskbar"),
];
const KILL: &str = "@force-kill";
const LAUNCH: &str = "@launch-hotkeys";
const TASKBAR: &str = "@hide-taskbar";
const PROTECTED: [&str; 4] = ["devenv.exe", "winword.exe", "excel.exe", "explorer.exe"];
/// How long the bar holds focus. Explorer keeps it out ~500 ms more, so ~1 s in total.
const PEEK_FOCUS_MS: u32 = 500;

const HK_KILL: i32 = 1;
const HK_TASKMGR: i32 = 2;
const HK_TERMINAL: i32 = 3;
const HK_PEEK: i32 = 4;
const HK_PIN: i32 = 5;

const T_ATTACH: usize = 1;
const T_PEEK: usize = 2;
const T_ICON: usize = 3;

const WM_TRAY: u32 = WM_APP + 1;
const CMD_NEW: usize = 1000;
const CMD_FOLDER: usize = 1001;
const CMD_QUIT: usize = 1002;

const CLASS: PCWSTR = w!("WinTweaksWnd");

thread_local! {
    static MAIN: Cell<HWND> = const { Cell::new(null_mut()) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static HOOK: Cell<HWINEVENTHOOK> = const { Cell::new(null_mut()) };
    // Remembered because EnumWindows skips the taskbar while Start is open.
    static BARS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    static PINNED: Cell<bool> = const { Cell::new(false) };
    static ENABLED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    /// The bar being shown briefly, and the window to give focus back to.
    static PEEK: Cell<Option<(HWND, HWND)>> = const { Cell::new(None) };
}

// ---- kill / launch ----

fn is_protected(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    PROTECTED.iter().any(|p| p.eq_ignore_ascii_case(name))
}

unsafe fn kill_foreground() {
    let win = GetForegroundWindow();
    if win.is_null() || win == GetShellWindow() { return }
    let mut pid = 0;
    GetWindowThreadProcessId(win, &mut pid);
    if pid <= 4 || pid == GetCurrentProcessId() { return }
    let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, 0, pid);
    if proc.is_null() { return } // elevated app: no rights, same as the mod
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // If the name can't be read we can't check the protected list, so don't kill.
    if QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len) != 0
        && !is_protected(&String::from_utf16_lossy(&buf[..len as usize]))
    {
        TerminateProcess(proc, 1);
    }
    CloseHandle(proc);
}

unsafe fn launch(exe: PCWSTR) -> bool {
    ShellExecuteW(null_mut(), w!("open"), exe, null(), null(), SW_SHOWNORMAL) as isize > 32
}

// ---- taskbar ----

unsafe fn pid_of(win: HWND) -> u32 {
    let mut pid = 0;
    GetWindowThreadProcessId(win, &mut pid);
    pid
}

/// A taskbar owned by Explorer. Other programs can own windows of the same class.
unsafe fn is_bar(win: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = GetClassNameW(win, buf.as_mut_ptr(), buf.len() as i32);
    let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    (class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd")
        && pid_of(win) == pid_of(GetShellWindow())
}

fn remember(win: HWND) {
    BARS.with_borrow_mut(|b| if !b.contains(&win) { b.push(win) });
}

unsafe extern "system" fn enum_proc(win: HWND, _: LPARAM) -> i32 {
    if is_bar(win) { remember(win) }
    1
}

unsafe fn bars() -> Vec<HWND> {
    EnumWindows(Some(enum_proc), 0);
    BARS.with_borrow_mut(|b| {
        b.retain(|&w| IsWindow(w) != 0);
        b.clone()
    })
}

fn may_show(win: HWND) -> bool {
    PINNED.get() || PEEK.get().is_some_and(|(bar, _)| bar == win)
}

unsafe fn hide_bars() {
    for b in bars() {
        if !may_show(b) { ShowWindowAsync(b, SW_HIDE); }
    }
}

/// Explorer re-shows its bars by itself (display change, auto-hide change, ...).
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, win: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW && is_bar(win) {
        remember(win);
        if !may_show(win) { ShowWindowAsync(win, SW_HIDE); }
    }
}

unsafe fn set_autohide(on: bool) {
    let mut d: APPBARDATA = zeroed();
    d.cbSize = size_of::<APPBARDATA>() as u32;
    d.lParam = if on { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP } as LPARAM;
    SHAppBarMessage(ABM_SETSTATE, &mut d);
}

/// Hook the current Explorer and hide its bars. Runs at start and after Explorer restarts.
unsafe fn attach() {
    let shell = GetShellWindow();
    if shell.is_null() || bars().is_empty() {
        SetTimer(MAIN.get(), T_ATTACH, 100, None); // Explorer isn't up yet: normal at sign-in
        return;
    }
    KillTimer(MAIN.get(), T_ATTACH);
    if !HOOK.get().is_null() { UnhookWinEvent(HOOK.get()); }
    HOOK.set(SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, null_mut(), Some(on_show),
        pid_of(shell), 0, WINEVENT_OUTOFCONTEXT));
    set_autohide(!PINNED.get());
    hide_bars();
}

unsafe fn monitor_rect(m: HMONITOR) -> RECT {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(m, &mut mi);
    mi.rcMonitor
}

/// Auto-hide leaves only a ~2 px sliver on screen.
fn is_collapsed(bar: RECT, mon: RECT) -> bool {
    let w = bar.right.min(mon.right) - bar.left.max(mon.left);
    let h = bar.bottom.min(mon.bottom) - bar.top.max(mon.top);
    w.min(h) < 8
}

unsafe fn peek() {
    if PINNED.get() { return }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let Some(bar) = bars().into_iter().find(|&b| MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) == mon)
    else { return };

    let fg = GetForegroundWindow();
    let back = match PEEK.get() {
        Some((old, back)) if old == fg => back, // pressed again while showing
        _ if fg.is_null() => GetShellWindow(),
        _ => fg,
    };
    PEEK.set(Some((bar, back)));
    hide_bars(); // a peek on another monitor ends here
    ShowWindow(bar, SW_SHOWNA);
    SetForegroundWindow(bar); // makes Explorer slide it out over other windows
    SetTimer(MAIN.get(), T_PEEK, PEEK_FOCUS_MS, None);
}

/// Give focus back, then wait for Explorer to slide the bar away (it waits while hovered).
unsafe fn peek_tick() {
    let Some((bar, back)) = PEEK.get() else {
        KillTimer(MAIN.get(), T_PEEK);
        return;
    };
    SetTimer(MAIN.get(), T_PEEK, 100, None);
    if GetForegroundWindow() == bar {
        SetForegroundWindow(back);
        return;
    }
    let mut r: RECT = zeroed();
    let alive = GetWindowRect(bar, &mut r) != 0;
    if !alive || is_collapsed(r, monitor_rect(MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST))) {
        KillTimer(MAIN.get(), T_PEEK);
        PEEK.set(None);
        hide_bars();
    }
}

unsafe fn toggle_pin() {
    let pin = !PINNED.get();
    PINNED.set(pin);
    PEEK.set(None);
    if pin {
        for b in bars() { ShowWindowAsync(b, SW_SHOWNA); }
    }
    set_autohide(!pin);
    hide_bars();
}

/// Stop managing the taskbar and leave it in Windows' normal auto-hide.
unsafe fn detach() {
    KillTimer(MAIN.get(), T_ATTACH);
    KillTimer(MAIN.get(), T_PEEK);
    if !HOOK.get().is_null() { UnhookWinEvent(HOOK.replace(null_mut())); }
    PINNED.set(false);
    PEEK.set(None);
    for b in bars() { ShowWindow(b, SW_SHOWNA); }
    set_autohide(true);
}

// ---- tray and switches ----

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

unsafe fn warn(text: &str) {
    MessageBoxW(null_mut(), wide(text).as_ptr(), w!("WinTweaks"), MB_ICONWARNING | MB_SETFOREGROUND);
}

fn is_enabled(name: &str) -> bool {
    ENABLED.with_borrow(|e| e.contains(name))
}

/// Start or stop one tweak or mod. Err is a message for the user.
unsafe fn apply(name: &str, on: bool) -> Result<(), String> {
    if !name.starts_with('@') {
        if on { return mods::start(name).map_err(|e| format!("{name} didn't start:\n\n{e}")) }
        mods::stop(name);
        return Ok(());
    }
    let mut taken = Vec::new();
    for (_, id, keys, vk, label) in HOTKEYS.iter().filter(|h| h.0 == name) {
        if !on { UnregisterHotKey(MAIN.get(), *id); }
        else if RegisterHotKey(MAIN.get(), *id, keys | MOD_NOREPEAT, *vk as u32) == 0 { taken.push(*label) }
    }
    if name == TASKBAR { if on { attach() } else { detach() } }
    if taken.is_empty() { Ok(()) } else { Err(format!("Another program already uses: {}", taken.join(", "))) }
}

unsafe fn toggle(name: &str) {
    let on = !is_enabled(name);
    let result = apply(name, on);
    // A mod that failed to start stays off; a tweak with one taken hotkey still counts as on.
    let on = on && (result.is_ok() || name.starts_with('@'));
    let saved = ENABLED.with_borrow_mut(|e| {
        if on { e.insert(name.into()); } else { e.remove(name); }
        mods::save_enabled(e)
    });
    if let Err(e) = result { warn(&e) }
    if let Err(e) = saved { warn(&format!("Couldn't save your choice: {e}")) }
}

unsafe fn tray_icon(add: bool) {
    let mut d: NOTIFYICONDATAW = zeroed();
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = MAIN.get();
    d.uID = 1;
    if !add {
        Shell_NotifyIconW(NIM_DELETE, &d);
        return;
    }
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = LoadImageW(GetModuleHandleW(null()), 1 as PCWSTR, IMAGE_ICON,
        GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0);
    for (to, from) in d.szTip.iter_mut().zip("WinTweaks".encode_utf16()) { *to = from }
    if Shell_NotifyIconW(NIM_ADD, &d) != 0 || Shell_NotifyIconW(NIM_MODIFY, &d) != 0 {
        KillTimer(MAIN.get(), T_ICON);
    } else {
        SetTimer(MAIN.get(), T_ICON, 2000, None); // no taskbar yet
    }
    DestroyIcon(d.hIcon);
}

unsafe fn open(path: &std::path::Path, app: PCWSTR) {
    let p = wide(path);
    if app.is_null() { ShellExecuteW(null_mut(), null(), p.as_ptr(), null(), null(), SW_SHOWNORMAL); }
    else {
        let quoted = wide(format!("\"{}\"", path.display()));
        ShellExecuteW(null_mut(), null(), app, quoted.as_ptr(), null(), SW_SHOWNORMAL);
    }
}

unsafe fn show_menu() {
    let menu = CreatePopupMenu();
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: &str, label: String| {
        names.push(name.into());
        let flags = if is_enabled(name) { MF_CHECKED } else { MF_UNCHECKED };
        AppendMenuW(menu, flags, names.len(), wide(label.replace('&', "&&")).as_ptr());
    };
    for (name, label) in BUILTIN { add(name, label.into()) }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    let found = mods::list();
    for m in &found {
        let stopped = is_enabled(m) && !mods::is_running(m);
        add(m, if stopped { format!("{m} (stopped)") } else { m.clone() });
    }
    if found.is_empty() { AppendMenuW(menu, MF_GRAYED, 0, w!("No mods in the folder yet")); }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, 0, CMD_NEW, w!("New mod..."));
    AppendMenuW(menu, 0, CMD_FOLDER, w!("Open mods folder"));
    AppendMenuW(menu, 0, CMD_QUIT, w!("Quit"));

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(MAIN.get()); // otherwise the menu won't close on an outside click
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, 0, MAIN.get(), null()) as usize;
    PostMessageW(MAIN.get(), WM_NULL, 0, 0);
    DestroyMenu(menu);
    match cmd {
        0 => {}
        CMD_NEW => match mods::create() {
            Ok(p) => open(&p, w!("notepad.exe")),
            Err(e) => warn(&format!("Couldn't create the mod: {e}")),
        },
        CMD_FOLDER => open(&mods::dir(), null()),
        CMD_QUIT => { DestroyWindow(MAIN.get()); }
        i => toggle(&names[i - 1]),
    }
}

// ---- plumbing ----

unsafe extern "system" fn wnd_proc(win: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => match wp as i32 {
            HK_KILL => kill_foreground(),
            HK_TASKMGR => { launch(w!("taskmgr.exe")); }
            HK_TERMINAL => if !launch(w!("wt.exe")) { launch(w!("powershell.exe")); },
            HK_PEEK => peek(),
            HK_PIN => toggle_pin(),
            _ => {}
        },
        WM_TIMER if wp == T_ATTACH => attach(),
        WM_TIMER if wp == T_PEEK => peek_tick(),
        WM_TIMER if wp == T_ICON => tray_icon(true),
        WM_TRAY if matches!(lp as u32, WM_RBUTTONUP | WM_LBUTTONUP) => show_menu(),
        WM_DESTROY => {
            if is_enabled(TASKBAR) { detach() }
            tray_icon(false);
            PostQuitMessage(0);
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.get() => {
            tray_icon(true);
            if is_enabled(TASKBAR) { attach() }
        }
        _ => return DefWindowProcW(win, msg, wp, lp),
    }
    0
}

fn main() {
    unsafe {
        let running = FindWindowW(CLASS, null());
        if std::env::args().any(|a| a == "--quit") {
            if !running.is_null() { PostMessageW(running, WM_CLOSE, 0, 0); }
            return;
        }
        CreateMutexW(null(), 1, w!("Local\\WinTweaks"));
        if GetLastError() == ERROR_ALREADY_EXISTS { return }

        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);

        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = GetModuleHandleW(null());
        wc.lpszClassName = CLASS;
        RegisterClassW(&wc);
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        // Hidden but top-level: message-only windows don't get the TaskbarCreated broadcast.
        let win = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, null(), WS_POPUP, 0, 0, 0, 0,
            null_mut(), null_mut(), wc.hInstance, null());
        if win.is_null() { return }
        MAIN.set(win);

        tray_icon(true);
        let on = mods::load_enabled().unwrap_or_else(|| BUILTIN.iter().map(|b| b.0.to_string()).collect());
        ENABLED.set(on.clone());
        let known = mods::list();
        let errors: Vec<String> = on.iter()
            .filter(|n| BUILTIN.iter().any(|b| b.0 == *n) || known.contains(n))
            .filter_map(|n| apply(n, true).err()).collect();
        if !errors.is_empty() { warn(&errors.join("\n\n")) }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_matches_file_name_only() {
        assert!(is_protected(r"C:\Windows\Explorer.EXE"));
        assert!(!is_protected(r"C:\explorer.exe\game.exe"));
        assert!(!is_protected(r"C:\x\notexcel.exe"));
    }

    #[test]
    fn collapsed_on_any_edge() {
        let mon = RECT { left: -1366, top: 110, right: 0, bottom: 878 };
        assert!(is_collapsed(RECT { left: -1366, top: 876, right: 0, bottom: 924 }, mon));
        assert!(!is_collapsed(RECT { left: -1366, top: 830, right: 0, bottom: 878 }, mon));
        assert!(is_collapsed(RECT { left: -1412, top: 110, right: -1364, bottom: 878 }, mon));
    }
}
