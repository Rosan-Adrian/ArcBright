<p align="center"><img src="assets/icon.png" width="96" alt=""></p>

<h1 align="center">ArcBright</h1>

<p align="center"><b>Brighter Arc Raiders, only while the game is in front.</b><br>
Brightness, contrast, gamma and colour. Alt-Tab and your screen is back to normal.</p>

<p align="center"><img src="assets/screenshot.png" alt="ArcBright window"></p>

Arc Raiders has no gamma slider, and NVIDIA's game filters are blocked in it. ArcBright changes the picture at the display level instead, and only while the game's window is in front:

- **Gamma, brightness, contrast** through the Windows gamma ramp. Works on every GPU, in fullscreen and borderless.
- **Colour (saturation)** through the graphics driver, picked by itself:
  - **AMD Radeon:** the same setting as *Custom Color → Saturation* in AMD Software: Adrenalin.
  - **NVIDIA GeForce:** the same setting as *Digital vibrance* in the NVIDIA Control Panel. Colour 100 % is the driver's normal (50 % vibrance), 150 % is 75 % vibrance, 200 % is 100 %.
- **Your own profiles.** Save the sliders under a name you choose, pick them again from a list, rename or delete them. They stay after a restart and mean the same on AMD and NVIDIA.
- **Only on the game's screen.** With two monitors, the other one is left alone.
- **Off on Alt-Tab**, back on when you return to the game. Also off when you exit ArcBright. If it is ever killed while on, it puts the screen back the next time it starts.
- One small EXE (about half a megabyte), no installation, nothing else to install: no .NET, no runtime. English and Romanian.

## Download and start

1. Download `ArcBright.exe` from **[Releases](../../releases/latest)** and start it.
2. Windows may show *"Windows protected your PC"* because the EXE is not signed. Click **More info → Run anyway**. Or build it yourself from source, see below.
3. Move **Gamma** first: it lifts the shadows, so you see into dark corners without washing out the sky. Or click a preset: *Bright* or *Brighter*.
4. Start Arc Raiders. The status turns green, *Active*, while the game is in front.

**My profiles:** when you like what the sliders do, click **Save…** and give it a name. Pick it from the list next time and the sliders go back to it. **Rename…** and **Delete** act on the profile chosen in the list; saving under a name you already have replaces that profile. Once you move a slider, the list shows no profile until you save or pick one again.

Tick **Preview on this screen** to see the settings on your desktop while you tune them. Close the window and ArcBright keeps running next to the clock; right-click the sun icon to exit. **Start with Windows** starts it there, hidden.

| Key | Does |
|---|---|
| Ctrl + Alt + B | ArcBright on / off, also in the game |

**Other games:** type the game's process name in *Game*, or click **Pick window…** and switch to the game within 5 seconds. Several names: separate with commas. Arc Raiders is `PioneerGame`.

## Full brightness range (optional)

Windows refuses very strong gamma curves unless one registry value is set. The presets work without it; the far ends of the sliders need it. **Unlock (admin)…** sets it after a Windows admin prompt, and it takes effect after one restart. It is the value display calibration tools use:

```
HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ICM  ->  GdiIcmGammaRange = 256 (DWORD)
```

## Good to know

- **HDR must be off** in Windows for the gamma part. With HDR on, Windows ignores gamma ramps.
- **Night light** and other gamma tools (f.lux, BrightRaider, monitor software) fight over the same ramp. Use one at a time.
- **Colour on Intel** is not supported. Brightness, contrast and gamma work on any card.
- **Colour is absolute:** 100 % sets the driver's normal while the game is in front, even if you had set more vibrance or saturation in the driver's own panel. Alt-Tab puts your own value back.

## Anti-cheat

ArcBright does **not** touch the game: no injection, no reading or writing game memory, no files changed, no input sent. It reads which window is in front and its process name from the Windows process list, then changes the display's gamma ramp and the AMD saturation or NVIDIA digital vibrance, like a control panel would. No anti-cheat vendor has confirmed or ruled anything out for tools like this, so use it at your own risk.

## How it works

Written in Rust with plain Win32 calls ([`windows-sys`](https://crates.io/crates/windows-sys)), no other libraries.

| File | Does |
|---|---|
| [`src/engine.rs`](src/engine.rs) | Watches the window in front (`SetWinEventHook`, plus a 1 s check) and turns the colours on or off |
| [`src/gamma.rs`](src/gamma.rs) | Builds the curve on top of the display's own ramp, `SetDeviceGammaRamp`, steps back if Windows refuses |
| [`src/amd.rs`](src/amd.rs) | AMD Display Library (`atiadlxx.dll`): finds the AMD display behind the Windows screen, sets saturation |
| [`src/nvidia.rs`](src/nvidia.rs) | NVAPI (`nvapi64.dll`): finds the NVIDIA display behind the Windows screen, sets digital vibrance |
| [`src/recovery.rs`](src/recovery.rs) | Saves the original values to disk while a change is on, restores them after a crash |
| [`src/ui.rs`](src/ui.rs) | The window, tray icon, hotkey and settings |
| [`src/profiles.rs`](src/profiles.rs) | Your own profiles in `profiles.ini`; [`src/namedlg.rs`](src/namedlg.rs) asks for the name |
| [`src/settings.rs`](src/settings.rs) | `settings.ini` |
| [`src/diag.rs`](src/diag.rs), [`src/tests.rs`](src/tests.rs) | `--diag` and the built-in tests |

Settings are kept in `%APPDATA%\ArcBright\settings.ini`, your own profiles next to it in `profiles.ini`. It is plain text, one `[Name]` section per profile with the four slider values, and it is written the moment you save, rename or delete. Colour is stored in ArcBright's own units, so the same file works on an AMD and an NVIDIA PC: copy it over to take your profiles along. Version 2 (Rust) reads and writes the same files as version 1 (C#), so updating keeps your settings and profiles.

**Something wrong?** Run `ArcBright.exe --diag` and attach `%APPDATA%\ArcBright\diag.txt` to an [issue](../../issues). It lists your screens, what Windows accepts and what the AMD or NVIDIA driver reports, and the screen flashes briefly while it tests. `ArcBright.exe --diag --read-only` only reads, nothing flashes.

## Build it yourself

Needs [Rust](https://rustup.rs) (the `x86_64-pc-windows-gnu` or `-msvc` toolchain). Run `build.cmd`: it runs `cargo build --release`, then [`tools/stamp.rs`](tools/stamp.rs) puts the icon, the manifest (per-monitor DPI, common controls 6) and the version info into `bin\ArcBright.exe`.

`windows-sys` stays on 0.60 on purpose: newer versions link through `raw-dylib`, which on the GNU toolchain needs `dlltool` and an assembler that rustup does not ship.

`ArcBright.exe --self-test report.txt` checks the file formats, profiles and the gamma curve without touching the display. Version 1, in C#, is in the git history.

The EXEs in Releases are built by GitHub Actions from this repository ([`build.yml`](.github/workflows/build.yml)), the same way: `build.cmd`, then the self-test.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [Rosan-Adrian](https://github.com/Rosan-Adrian)
- Approvers: [Rosan-Adrian](https://github.com/Rosan-Adrian)

Only EXEs built by GitHub Actions from this repository are signed, and each release is approved by hand before it is signed.

**Privacy:** this program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. Its one link, *GitHub*, opens this page in your browser when you click it.

## Remove it

Untick *Start with Windows*, right-click the tray icon → *Exit*, delete `ArcBright.exe` and `%APPDATA%\ArcBright`. Optionally delete `GdiIcmGammaRange` from the registry key above.

---

## Română

**Arc Raiders mai luminos, doar cât timp jocul e în față.** Luminozitate, contrast, gamma și culoare; la Alt-Tab ecranul revine la normal.

1. Descarcă `ArcBright.exe` din **[Releases](../../releases/latest)** și pornește-l. Dacă Windows zice *„Windows protected your PC”*: **More info → Run anyway**.
2. Mută întâi **Gamma**: luminează umbrele fără să ardă cerul. Sau apasă *Luminos* / *Foarte luminos*.
3. Pornește jocul: starea devine verde, *Activ*, cât timp jocul e în față.

- **Culoarea** merge pe plăci AMD Radeon (Saturation) și NVIDIA GeForce (Digital vibrance), alege singur; luminozitatea, contrastul și gamma pe orice placă.
- **Profilele mele:** potrivești glisoarele, apeși **Salvează…** și îi dai un nume. Data viitoare îl alegi din listă. **Redenumește…** și **Șterge** lucrează pe profilul ales în listă. Rămân după repornire, în `%APPDATA%\ArcBright\profiles.ini`, și merg la fel pe AMD și NVIDIA: poți copia fișierul pe alt PC.
- **Ctrl + Alt + B** pornește / oprește, și din joc.
- Închizi fereastra și ArcBright rămâne lângă ceas; click dreapta pe soare → *Ieșire*.
- **HDR** trebuie să fie oprit în Windows.
- **Deblochează (admin)…** permite valori mai mari; funcționează după o repornire.
- Din 2.0.0 e scris în Rust: un singur EXE mic, fără .NET. Păstrează setările și profilele de la versiunea 1.
- Nu atinge jocul: nu injectează nimic, nu citește memoria jocului, nu apasă taste. Totuși, folosește-l pe propria răspundere.

---

Inspired by tools like BrightRaider and VibranceGUI; the code here is written from scratch. ArcBright is not affiliated with Embark Studios. Arc Raiders is a trademark of its owner. [MIT License](LICENSE).
