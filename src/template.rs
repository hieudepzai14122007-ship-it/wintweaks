// A WinTweaks mod is one ordinary Rust program (standard library only, no Cargo).
// WinTweaks compiles it when you tick it in the tray menu and ends it when you untick it.
// After editing: untick, then tick again.
//
// This example: Ctrl+Alt+N opens Notepad.
#![windows_subsystem = "windows"]

#[link(name = "user32")]
extern "system" {
    fn RegisterHotKey(hwnd: isize, id: i32, modifiers: u32, key: u32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
}

#[repr(C)]
struct Msg { hwnd: isize, message: u32, wparam: usize, lparam: isize, time: u32, x: i32, y: i32 }

const ALT: u32 = 1;
const CTRL: u32 = 2;
const NO_REPEAT: u32 = 0x4000;
const WM_HOTKEY: u32 = 0x312;

fn main() {
    unsafe {
        if RegisterHotKey(0, 1, CTRL | ALT | NO_REPEAT, 'N' as u32) == 0 { return }
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            if msg.message == WM_HOTKEY {
                let _ = std::process::Command::new("notepad.exe").spawn();
            }
        }
    }
}
