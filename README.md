<img src="src/icon.ico" width="64" alt="">

# WinTweaks

A small Windows 11 tray app with a few built-in tweaks and a `mods` folder for your own. It is written in Rust, does not inject code into other programs, and uses no CPU while idle.

## Built-in tweaks

| Tweak | Hotkey | What it does |
|---|---|---|
| Force kill | Alt+Q | Ends the active app at once. Unsaved work is lost. Visual Studio, Word, Excel and Explorer are protected. |
| Launch hotkeys | Alt+Shift+T | Opens Task Manager |
| | Ctrl+Alt+T | Opens Windows Terminal, or PowerShell if it is missing |
| Hide taskbar | Alt+Esc | Shows the hidden taskbar for about a second |
| | Alt+` | Keeps the taskbar shown, or hides it again |

Click the tray icon to switch each one on or off. All three are on at first start, **so the taskbar disappears until you press one of its hotkeys or untick "Hide taskbar"**. That tweak also turns on Windows' own taskbar auto-hide.

## Install

1. Download `wintweaks.exe` from the [latest release](https://github.com/hieudepzai14122007-ship-it/wintweaks/releases/latest).
2. Put it in its own folder that you can write to, and run it. It keeps its settings (`enabled.txt`) and the `mods` folder next to itself.

The exe isn't code-signed, so Windows SmartScreen may warn you the first time.

To start it as soon as you sign in, run this in PowerShell from its folder (no admin needed):

```powershell
$me = "$env:USERDOMAIN\$env:USERNAME"
Register-ScheduledTask WinTweaks `
  -Action (New-ScheduledTaskAction -Execute "$PWD\wintweaks.exe") `
  -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $me) `
  -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0 -Priority 4)
```

The Startup folder works too, but Windows opens those programs one after another, which can take a minute or more. `Unregister-ScheduledTask WinTweaks` undoes it.

`wintweaks.exe --quit` stops it and gives the taskbar back.

To build it yourself, install [Rust](https://rustup.rs) with the MSVC toolchain and run:

```powershell
cargo build --release
```

## Mods

A mod is one Rust file or one `.exe` in the `mods` folder. Rust files need [Rust](https://rustup.rs) installed; `.exe` mods do not.

1. Choose **New mod...** in the tray menu. This creates a working example and opens it in Notepad.
2. Tick the mod in the menu. WinTweaks compiles it with `rustc` and runs it.
3. After an edit, untick it and tick it again.

Things to know:

- Each mod is its own process, so a crash in one does not affect the rest. Mods end when WinTweaks ends.
- Mods can use the Rust standard library and the Windows API, but not other crates.
- Mods are ordinary programs with your permissions. Only tick files you trust.
- Unticking a mod ends it immediately, without a chance to clean up.
- Windhawk mods do not work here. They rely on code injection.

### Included: `drag-windows.rs`

Copy [mods/drag-windows.rs](mods/drag-windows.rs) into your `mods` folder and tick it. Without Rust, use `drag-windows.exe` from the [latest release](https://github.com/hieudepzai14122007-ship-it/wintweaks/releases/latest) instead.

- **Left Alt + drag** moves a window from anywhere inside it.
- **Left Alt + right-drag** resizes it from the nearest corner.

Fullscreen windows are left alone, and so are apps that use Alt+drag themselves (Photoshop, Blender and others, listed at the top of the file).

### Included: `win-key-launcher.rs`

Tapping the Windows key opens your app launcher instead of Start. It presses **Alt+Space**, so it works with any launcher that registers that hotkey; for another one, change the constants at the top of the file. Without Rust, use `win-key-launcher.exe` from the [latest release](https://github.com/hieudepzai14122007-ship-it/wintweaks/releases/latest).

- Win+E, Win+D and other combinations work as usual, and Ctrl+Esc still opens Start.
- If no program has claimed Alt+Space, the Windows key opens Start as before.
- While a program running as administrator is in front, the key opens Start.

## Limits

- Programs running as administrator can't be killed, moved or resized unless WinTweaks also runs as administrator.
- Hotkeys and the protected list are constants at the top of [src/main.rs](src/main.rs).
- Tested on one Windows 11 PC with two monitors.

## Credits

The built-in tweaks replace these [Windhawk](https://windhawk.net) mods with a separate implementation: *Force Kill Active Window* by vfxturjo and *Taskbar auto-hide fine tuning* by m417z.

## License

[MIT](LICENSE)
