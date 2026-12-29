// Left Alt + drag:        move the window under the mouse, from anywhere in it.
// Left Alt + right-drag:  resize it from the nearest corner.
// Alt+click without dragging still reaches the app as usual.
#![windows_subsystem = "windows"]
use std::cell::Cell;
use std::mem::{size_of, zeroed};
use std::sync::{Condvar, Mutex};

// ---- settings ----
/// Apps that use Alt+drag themselves: start of the exe name, lowercase.
const IGNORED: [&str; 9] = ["photoshop", "illustrator", "afterfx", "adobe premiere", "blender", "krita", "gimp", "maya", "3dsmax"];
/// Moving less than this many pixels counts as a click.
const THRESHOLD: i32 = 5;
const MIN_SIZE: (i32, i32) = (200, 120);

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
struct Rect { l: i32, t: i32, r: i32, b: i32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct Msg { hwnd: isize, message: u32, wparam: usize, lparam: isize, time: u32, pt: Point }
#[repr(C)]
struct KeyEvent { vk: u32, scan: u32, flags: u32, time: u32, extra: usize }
#[repr(C)]
struct MouseEvent { pt: Point, data: u32, flags: u32, time: u32, extra: usize }
#[repr(C)]
struct Placement { len: u32, flags: u32, show: u32, min: Point, max: Point, normal: Rect }
#[repr(C)]
struct MonitorInfo { size: u32, full: Rect, work: Rect, flags: u32 }
type Hook = unsafe extern "system" fn(i32, usize, isize) -> isize;

#[link(name = "user32")]
extern "system" {
    fn SetWindowsHookExW(id: i32, f: Hook, module: isize, thread: u32) -> isize;
    fn UnhookWindowsHookEx(hook: isize) -> i32;
    fn CallNextHookEx(hook: isize, code: i32, wp: usize, lp: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn PostMessageW(win: isize, msg: u32, wp: usize, lp: isize) -> i32;
    fn SetProcessDpiAwarenessContext(ctx: isize) -> i32;
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
    fn mouse_event(flags: u32, x: i32, y: i32, data: u32, extra: usize);
    fn WindowFromPoint(p: Point) -> isize;
    fn GetAncestor(win: isize, flags: u32) -> isize;
    fn GetWindowLongW(win: isize, index: i32) -> i32;
    fn GetWindowRect(win: isize, r: *mut Rect) -> i32;
    fn GetWindowPlacement(win: isize, p: *mut Placement) -> i32;
    fn GetWindowThreadProcessId(win: isize, pid: *mut u32) -> u32;
    fn IsZoomed(win: isize) -> i32;
    fn MonitorFromWindow(win: isize, flags: u32) -> isize;
    fn GetMonitorInfoW(mon: isize, info: *mut MonitorInfo) -> i32;
    fn SetForegroundWindow(win: isize) -> i32;
    fn SetWindowPlacement(win: isize, p: *const Placement) -> i32;
    fn SetWindowPos(win: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
}
#[link(name = "dwmapi")]
extern "system" {
    fn DwmFlush() -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn QueryFullProcessImageNameW(p: isize, flags: u32, buf: *mut u16, len: *mut u32) -> i32;
}

const LEFT_ALT: u32 = 0xA4;
const MARK: usize = 0x5754_4457; // our own replayed clicks
const REPLAY: u32 = 0x8000; // WM_APP
const WS_THICKFRAME: i32 = 0x40000;
const WS_CAPTION: i32 = 0xC00000;

#[derive(Clone, Copy)]
struct Drag {
    win: isize,
    resize: bool,
    start: Point,
    base: Rect,
    /// Which corner a resize pulls: right / bottom, else left / top.
    right: bool,
    bottom: bool,
    moving: bool,
}

thread_local! {
    static MOUSE_HOOK: Cell<isize> = const { Cell::new(0) };
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

fn target_rect(d: &Drag, p: Point) -> Rect {
    let (dx, dy) = (p.x - d.start.x, p.y - d.start.y);
    let mut r = d.base;
    if !d.resize { return Rect { l: r.l + dx, t: r.t + dy, r: r.r + dx, b: r.b + dy } }
    if d.right { r.r = (r.r + dx).max(r.l + MIN_SIZE.0) } else { r.l = (r.l + dx).min(r.r - MIN_SIZE.0) }
    if d.bottom { r.b = (r.b + dy).max(r.t + MIN_SIZE.1) } else { r.t = (r.t + dy).min(r.b - MIN_SIZE.1) }
    r
}

/// Where a maximized window goes when pulled loose: normal size, same spot under the mouse.
fn restored(max: Rect, normal: Rect, p: Point) -> Rect {
    let (w, h) = (normal.r - normal.l, normal.b - normal.t);
    let part = |v: i32, len: i32, new: i32| (v as i64 * new as i64 / len.max(1) as i64) as i32;
    let l = p.x - part(p.x - max.l, max.r - max.l, w);
    let t = p.y - part(p.y - max.t, max.b - max.t, h);
    Rect { l, t, r: l + w, b: t + h }
}

unsafe fn is_ignored(win: isize) -> bool {
    let mut pid = 0;
    GetWindowThreadProcessId(win, &mut pid);
    let p = OpenProcess(0x1000, 0, pid);
    if p == 0 { return true }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(p);
    let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
    let name = path.rsplit('\\').next().unwrap_or("");
    ok == 0 || IGNORED.iter().any(|i| name.starts_with(i))
}

/// Start tracking a press, if it is on a window we may move.
unsafe fn begin(p: Point, resize: bool) -> Option<Drag> {
    let win = GetAncestor(WindowFromPoint(p), 2);
    if win == 0 { return None }
    let style = GetWindowLongW(win, -16);
    // Real app windows only: the desktop, bars, menus and overlays have neither style.
    let sizable = style & WS_THICKFRAME != 0;
    if !sizable && (resize || style & WS_CAPTION != WS_CAPTION) { return None }
    let mut base: Rect = zeroed();
    if GetWindowRect(win, &mut base) == 0 { return None }
    let mut mon: MonitorInfo = zeroed();
    mon.size = size_of::<MonitorInfo>() as u32;
    GetMonitorInfoW(MonitorFromWindow(win, 2), &mut mon);
    if base == mon.full || is_ignored(win) { return None } // fullscreen game or video
    let (right, bottom) = (p.x >= (base.l + base.r) / 2, p.y >= (base.t + base.b) / 2);
    Some(Drag { win, resize, start: p, base, right, bottom, moving: false })
}

/// The newest position wanted. Older ones that weren't applied yet are simply replaced.
struct Job { win: isize, rect: Rect, first: bool }
static JOB: Mutex<Option<Job>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

fn submit(d: &Drag, p: Point, first: bool) {
    let mut job = JOB.lock().unwrap();
    let first = first || job.as_ref().is_some_and(|j| j.first && j.win == d.win);
    *job = Some(Job { win: d.win, rect: target_rect(d, p), first });
    WAKE.notify_one();
}

/// Moves windows on its own thread, at most once per screen frame. Waiting for the app here means
/// updates never pile up in a slow one, and never hold up the mouse.
unsafe fn mover() {
    loop {
        let job = WAKE.wait_while(JOB.lock().unwrap(), |j| j.is_none()).unwrap().take();
        let Some(Job { win, rect: r, first }) = job else { continue };
        if first {
            block_menu(); // for the app that was in front
            SetForegroundWindow(win);
            block_menu(); // and for this one
        }
        if IsZoomed(win) != 0 {
            let mut pl: Placement = zeroed();
            pl.len = size_of::<Placement>() as u32;
            GetWindowPlacement(win, &mut pl);
            (pl.show, pl.normal) = (1, r);
            SetWindowPlacement(win, &pl);
        }
        SetWindowPos(win, 0, r.l, r.t, r.r - r.l, r.b - r.t, 0x4 | 0x10); // no z-order change, no activate
        DwmFlush();
    }
}

/// Press an unused key, so letting go of Alt doesn't open the app's menu bar.
unsafe fn block_menu() {
    keybd_event(0xE8, 0, 0, MARK);
    keybd_event(0xE8, 0, 2, MARK);
}

unsafe fn on_move(d: &mut Drag, p: Point) {
    if !d.moving {
        if (p.x - d.start.x).abs() < THRESHOLD && (p.y - d.start.y).abs() < THRESHOLD { return }
        d.moving = true;
        // A maximized window being moved shrinks to its normal size; one being resized starts full size.
        if IsZoomed(d.win) != 0 && !d.resize {
            let mut pl: Placement = zeroed();
            pl.len = size_of::<Placement>() as u32;
            GetWindowPlacement(d.win, &mut pl);
            d.base = restored(d.base, pl.normal, d.start);
        }
        submit(d, p, true);
    } else {
        submit(d, p, false);
    }
}

unsafe extern "system" fn on_mouse(code: i32, wp: usize, lp: isize) -> isize {
    let next = || CallNextHookEx(0, code, wp, lp);
    let e = &*(lp as *const MouseEvent);
    if code < 0 || e.extra == MARK { return next() }
    let held = |vk: i32| GetAsyncKeyState(vk) < 0;
    match wp {
        0x201 | 0x204 => { // left / right down
            DRAG.set(None); // left over if a button release was never seen (lock screen)
            if held(LEFT_ALT as i32) && !held(0x10) && !held(0x11) && !held(0x5B) && !held(0x5C) {
                if let Some(d) = begin(e.pt, wp == 0x204) {
                    DRAG.set(Some(d));
                    return 1;
                }
            }
        }
        0x200 => if let Some(mut d) = DRAG.get() {
            on_move(&mut d, e.pt);
            DRAG.set(Some(d));
        } else if !held(LEFT_ALT as i32) {
            unhook(); // the Alt release was never seen
        },
        0x202 | 0x205 => if let Some(d) = DRAG.get().filter(|d| d.resize == (wp == 0x205)) {
            DRAG.set(None);
            if d.moving {
                submit(&d, e.pt, false);
                block_menu();
            } else {
                // Just a click: hand it to the app after all. Not from in here, or this release leaks through too.
                PostMessageW(0, REPLAY, d.resize as usize, 0);
            }
            if !held(LEFT_ALT as i32) { unhook() }
            return 1;
        },
        _ => {}
    }
    next()
}

fn unhook() {
    let h = MOUSE_HOOK.replace(0);
    if h != 0 { unsafe { UnhookWindowsHookEx(h); } }
}

/// The mouse is only watched while Alt is down.
unsafe extern "system" fn on_key(code: i32, wp: usize, lp: isize) -> isize {
    let e = &*(lp as *const KeyEvent);
    if code >= 0 && e.vk == LEFT_ALT {
        let down = wp == 0x100 || wp == 0x104;
        if down && MOUSE_HOOK.get() == 0 {
            MOUSE_HOOK.set(SetWindowsHookExW(14, on_mouse, GetModuleHandleW(std::ptr::null()), 0));
        } else if !down && DRAG.get().is_none() {
            unhook();
        }
    }
    CallNextHookEx(0, code, wp, lp)
}

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(-4); // real pixels on every monitor
        if SetWindowsHookExW(13, on_key, GetModuleHandleW(std::ptr::null()), 0) == 0 { return }
        std::thread::spawn(|| mover());
        let mut msg: Msg = zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            if msg.message == REPLAY {
                let (down, up) = if msg.wparam != 0 { (0x8, 0x10) } else { (0x2, 0x4) };
                mouse_event(down, 0, 0, 0, MARK);
                mouse_event(up, 0, 0, 0, MARK);
            }
        }
    }
}

#[test]
fn geometry() {
    let base = Rect { l: 100, t: 100, r: 900, b: 700 };
    let at = |x, y| Point { x, y };
    let mut d = Drag { win: 0, resize: false, start: at(500, 400), base, right: true, bottom: true, moving: true };
    assert_eq!(target_rect(&d, at(510, 380)), Rect { l: 110, t: 80, r: 910, b: 680 });
    d.resize = true;
    assert_eq!(target_rect(&d, at(550, 450)), Rect { l: 100, t: 100, r: 950, b: 750 });
    assert_eq!(target_rect(&d, at(-5000, -5000)), Rect { l: 100, t: 100, r: 300, b: 220 });
    (d.right, d.bottom) = (false, false);
    assert_eq!(target_rect(&d, at(5000, 5000)), Rect { l: 700, t: 580, r: 900, b: 700 });
    // the middle of a maximized window stays the middle
    assert_eq!(restored(Rect { l: 0, t: 0, r: 1920, b: 1080 }, base, at(960, 540)), Rect { l: 560, t: 240, r: 1360, b: 840 });
}
