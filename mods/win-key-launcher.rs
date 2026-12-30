// Tap the Windows key: open your app launcher (whatever uses Alt+Space) instead of Start.
// Win+E, Win+D and the rest work as usual, and Ctrl+Esc still opens Start.
// While no program has claimed Alt+Space, the Windows key opens Start as before.
#![windows_subsystem = "windows"]
use std::cell::Cell;

// ---- settings: the launcher's hotkey ----
const MODIFIER: u8 = ALT;
const KEY: u8 = 0x20; // Space

const ALT: u8 = 0x12;
const HOTKEY_ALT: u32 = 1; // MODIFIER, as RegisterHotKey spells it
const LWIN: u32 = 0x5B;
const RWIN: u32 = 0x5C;
const MARK: usize = 0x5754_574B; // our own key presses
const TAPPED: u32 = 0x8000; // WM_APP

#[repr(C)]
struct Msg { hwnd: isize, message: u32, wparam: usize, lparam: isize, time: u32, x: i32, y: i32 }
#[repr(C)]
struct KeyEvent { vk: u32, scan: u32, flags: u32, time: u32, extra: usize }

#[link(name = "user32")]
extern "system" {
    fn SetWindowsHookExW(id: i32, f: unsafe extern "system" fn(i32, usize, isize) -> isize, module: isize, thread: u32) -> isize;
    fn CallNextHookEx(hook: isize, code: i32, wp: usize, lp: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn PostMessageW(win: isize, msg: u32, wp: usize, lp: isize) -> i32;
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
    fn RegisterHotKey(win: isize, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(win: isize, id: i32) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

thread_local! {
    /// The Windows key went down and nothing else has been pressed since.
    static ALONE: Cell<bool> = const { Cell::new(false) };
}

/// Some program has the launcher's hotkey: we can't get it ourselves.
unsafe fn launcher_running() -> bool {
    if RegisterHotKey(0, 1, HOTKEY_ALT, KEY as u32) == 0 { return true }
    UnregisterHotKey(0, 1);
    false
}

unsafe extern "system" fn on_key(code: i32, wp: usize, lp: isize) -> isize {
    let e = &*(lp as *const KeyEvent);
    if code >= 0 && e.extra != MARK {
        let down = wp == 0x100 || wp == 0x104;
        let held = |vk: u32| GetAsyncKeyState(vk as i32) < 0;
        if e.vk != LWIN && e.vk != RWIN {
            if down { ALONE.set(false) }
        } else if down {
            // held already: just the key repeating
            if !held(e.vk) { ALONE.set(![0x10, 0x11, 0x12, LWIN, RWIN].into_iter().any(held)) }
        } else if ALONE.replace(false) && launcher_running() {
            // Swallow the release and send it from the message loop, with a key press before it:
            // Start only opens when the Windows key goes up with nothing pressed in between.
            PostMessageW(0, TAPPED, e.vk as usize, 0);
            return 1;
        }
    }
    CallNextHookEx(0, code, wp, lp)
}

unsafe fn press(vk: u8, up: bool) {
    let extended = vk as u32 == LWIN || vk as u32 == RWIN;
    keybd_event(vk, 0, up as u32 * 2 | extended as u32, MARK);
}

fn main() {
    unsafe {
        if SetWindowsHookExW(13, on_key, GetModuleHandleW(std::ptr::null()), 0) == 0 { return }
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            if msg.message != TAPPED { continue }
            const UNUSED: u8 = 0xE8;
            for (vk, up) in [(UNUSED, false), (UNUSED, true), (msg.wparam as u8, true), (MODIFIER, false), (KEY, false), (KEY, true), (MODIFIER, true)] {
                press(vk, up);
            }
        }
    }
}
