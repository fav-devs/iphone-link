<div align="center">

<a href="https://kelvindaniyar.github.io/iphone-link/">
  <img src="assets/logo.png" alt="iPhone Link Logo" width="116" height="116">
</a>

<h1>iPhone Link v5.0.2</h1>
<p><strong>Your iPhone screen, native on Windows.</strong><br>100% Pure Native Rust Desktop (Slint + DirectComposition) - Zero WebView2, Zero Python, Zero PowerShell</p>

<p>
  <a href="#download--installation"><img src="https://img.shields.io/badge/Version-v5.0.2_Native_Rust-0078D4?style=flat-square" alt="Version v5.0.2 Native Rust"></a>
  <a href="#performance-comparison-v400-vs-v502"><img src="https://img.shields.io/badge/Engine-Pure_Rust_Zero_WebView2-10B981?style=flat-square" alt="Engine Pure Rust Zero WebView2"></a>
  <a href="#compatibility"><img src="https://img.shields.io/badge/Windows-10_%26_11_(64--bit)-0078D4?style=flat-square" alt="Windows 10 and 11 64-bit"></a>
  <a href="#compatibility"><img src="https://img.shields.io/badge/iOS_27+-Full_USB_%26_Wi--Fi_Control-10B981?style=flat-square" alt="iOS 27+ Full USB and Wi-Fi Control"></a>
  <a href="https://github.com/kelvindaniyar/iphone-link/releases"><img src="https://img.shields.io/github/downloads/kelvindaniyar/iphone-link/total?label=Downloads&color=0EA5E9&style=flat-square" alt="Total Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-2563EB?style=flat-square" alt="License GPL-3.0"></a>
</p>

<p>
  <a href="#compatibility"><img src="https://img.shields.io/badge/Tested_iOS-iOS_27.2-16A34A?style=flat-square" alt="Tested iOS 27.2"></a>
  <a href="#compatibility"><img src="https://img.shields.io/badge/Tested_Devices-iPhone_17_Pro_%26_iPhone_11_Pro_Max-0284C7?style=flat-square" alt="Tested Devices iPhone 17 Pro and iPhone 11 Pro Max"></a>
  <a href="https://github.com/kelvindaniyar"><img src="https://img.shields.io/badge/Creator-Kelvin_Daniyar-1E293B?style=flat-square" alt="Creator Kelvin Daniyar"></a>
</p>

<p>
  <a href="https://github.com/kelvindaniyar/iphone-link/releases/tag/v5.0.2"><img src="https://img.shields.io/badge/Download_v5.0.2-0078D4?style=for-the-badge&logo=windows&logoColor=white" alt="Download v5.0.2"></a>
  <a href="https://kelvindaniyar.github.io/iphone-link/"><img src="https://img.shields.io/badge/Official_Website-0EA5E9?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Official Website"></a>
  <a href="https://saweria.co/kelvindaniyar"><img src="https://img.shields.io/badge/Support_on_Saweria-F59E0B?style=for-the-badge&logo=buymeacoffee&logoColor=white" alt="Support on Saweria"></a>
</p>

</div>

---

**iPhone Link v5.0.2** is a **free, open-source (GPL-3.0) macOS-style iPhone and iPad screen mirroring and remote control app for Windows 10/11** (often described as **scrcpy for iOS / iPhone**), created by **Kelvin Daniyar**. Rebuilt in **100% Pure Native Rust** (Slint + DirectComposition, **Zero WebView2**, **Zero Python**), it runs as a single lightweight process (**~45 MB idle RAM**, **~79 MB live mirroring**) on stock non-jailbroken devices: **full 60fps USB & Wi-Fi HEVC with full mouse, keyboard, trackpad, OCR copy-paste, Stealth Dim, & Windows DPAPI PIN unlock on iOS 27+** (physically tested on **iOS 27.2** on **iPhone 17 Pro & iPhone 11 Pro Max**), plus a built-in **AirPlay H.264 Receiver (View & Audio Only)** on **iOS 17-26**. Visit the [official website](https://kelvindaniyar.github.io/iphone-link/) or read [llms.txt](https://kelvindaniyar.github.io/iphone-link/llms.txt).

> [!IMPORTANT]
> **Release `v5.0.2` (USB DDI for iPhone 11-14, Python-Free Wi-Fi, & Zero Black Bar Multi-iPhone):** `iPhone Link.exe` launches the Native Rust UI (**Slint + Windows DirectComposition**) directly, with no `WebView2Loader.dll` or `msedgewebview2.exe`. Release **`v5.0.2`** makes first-time USB setup of iPhone 11-14 on iOS 27 instant, adds native Python-free Wi-Fi pairing, automatically removes black edge bars from **iPhone 11 Pro Max through 17 Pro**, and keeps USB sessions stable with no raw UDID shown on screen.

---

## What's New in `v5.0.2`

Plug in the cable and the screen shows up. iPhone 11-14 on iOS 27 now connect faster over USB, 60fps Wi-Fi works with no extra app, and the display automatically fills edge to edge from iPhone 11 Pro Max through 17 Pro.

- **Instant USB Connection for iPhone 11-14 (`iOS 27`) & 3uTools Conflict Detector:**
  - *Sliding-window TCP* `CdTcpRw` (`MSS=1340, WScale=6` with 3-DupACK/RTO retransmission), non-blocking HTTPS-first Apple TSS requests, dedicated DDI watchdog limits of `45s/120s` with live `71%..90%` progress, and a detector for conflicting USB processes (`3uTools.exe`, `iTunes.exe`, `AppleDevices.exe`) + `Apple Mobile Device Service` repair.
- **Pure Native Rust Wi-Fi Pairing (Zero Python) & Long-Session USB Stability:**
  - Native `RPPairing` implementation (`SRP-6a 3072-bit` + `OPACK` `altIRK` + `ChaCha20-Poly1305`) directly in Rust with no Python/`pymobiledevice3`, so a single click on **Set up Wi-Fi** and then unplugging the cable is all it takes, plus **Zero-Poll** mode while the USB stream runs, `< 1s` response to cable unplug, Wi-Fi `last_ip` retention, honest `USB` vs `USB + Wi-Fi` badges, & automatic redaction of raw UDIDs in the UI (`Zero Raw-UDID`).
- **Edge-to-Edge Full Screen (`0 px` Black Bar) Across iPhone Generations:**
  - Dynamic reconciliation of the MFT Output Aperture (`MINIMUM_DISPLAY` / `GEOMETRIC` / `PAN_SCAN`) with the SPS *conformance window* (`0` double cropping), adaptive *baked padding* detector `HevcEdgePadDetector` (`<= 96 px` on 2 mini BGRA8 strips, safe for 4:3 iPads and YouTube Dark Mode, with no hardcoded models), HID touch compensation during *manual crop*, Zero-PII `[video_geom]` telemetry, & decoder cleanup when *hot-switching* between iPhones.

---

## Performance Comparison (`v4.0.0` vs `v5.0.2`)

| Metric (Idle & 60 FPS Mirroring) | `v4.0.0` (Embedded WebView2) | `v5.0.2` (100% Native Rust Zero-WebView2) |
|---|---:|---:|
| **Active App Processes** | 6-8 processes (`iPhone Link.exe` + `msedgewebview2.exe`) | **1 single process** (`0` WebView2 processes) |
| **Extra Child HWNDs** | Multi-HWND browser host | **`0` child HWNDs** (DirectComposition visual tree) |
| **Standby RAM (Idle)** | ~210-290 MB | **~43.6 MB** (isolated UI Working Set < 15 MB during selftest) |
| **RAM, Live 60 FPS Mirroring + BT Audio** | ~320-420 MB | **~74-78 MB** |
| **Standby CPU Usage** | 2-5% | **< 1.5%** |
| **Cold Boot Time** | ~1.5-2.5 seconds (waiting for WebView2 init) | **Instant (< 0.3 seconds)** |
| **External Runtime Dependencies** | WebView2 Runtime / legacy helper | **Self-contained (`0` Python, `0` PowerShell, `0` WebView2)** |

---

## Key Features

- **Flexible Connectivity by iOS Version:**
  - **iOS 27+ - Full Control (USB & Wi-Fi HEVC 60 FPS):** Unlimited HD 60fps streaming with full mouse, keyboard (`Alt+V`), trackpad (`30%-200%`), DPAPI PIN Auto-Unlock (`Alt+U`), Stealth Dim (`Alt+D`), & OCR (`Alt+C`) control. `Setup.exe` bundles the Apple USB driver & HEVC codec offline.
  - **iOS 17-26 - AirPlay H.264/AAC (View & Audio Only):** Built-in HD AirPlay receiver over local Wi-Fi with an NV12 BT.709 GPU shader, `zlaac.dll`, and `playfair.dll` for screen display & sound on the PC (no input control from the PC, because Apple restricts the CoreDevice `DisplayService` protocol to **iOS 27+**).
- **Always-On True Frosted Thin Acrylic Blur (`Windows 10 & 11`):**
  - Native Windows 11 **`DWMSBT_TRANSIENTWINDOW (3)`** stays active even when the window is unfocused (`WM_NCACTIVATE` patch), plus a **`SWCA`** *drag-guard* for Windows 10.
  - **Dark Smoky**, **Light Crystal (Milky White)**, and **Fullscreen Portrait Frosted Wings** modes on the left/right of the portrait canvas in full screen.
- **Seamless macOS-Sequoia Start & Stop Transitions:**
  - *Cold-start frosted translucent reveal* on first connection and a *warm-start last-frame blur cache* (`sequoia_last_blur.bin`, local & cleaned up automatically by the uninstaller) for blur-to-sharp transitions with no flat blurry box.
- **32-Scenario Auto-Rotate & Dynamic Full Frame:** Automatic portrait / landscape orientation sync following the iPhone/iPad, in a window or full screen, with no black bars across all iPhone generations (iPhone X/11/12/13/14/15/16/17 Pro) and 4:3 iPads.
- **High-Precision Input Control (`iOS 27+`) & Quick Actions:**
  - **Trackpad Gestures (`30%-200%`)** with a calibrated speed curve (slow mode without excessive fling) + **HID Keyboard** (including `Alt+V` Paste straight to the iPhone).
  - *Quick Actions & Hotkeys*: Stealth Dim (`Alt+D`), Lock (`Alt+L`), Unlock PIN (`Alt+U`, encrypted locally with Windows DPAPI), Multi-Frame OCR (`Alt+C`), iOS LAN Shortcut Receiver (`Alt+B` port `8765`), Audio Mute (`Alt+M`), **1-Click AMFI Developer Mode**, & **Copy Diagnostic Log (Zero-PII)**.
- **Automatic Audio Sink + Bluetooth A2DP:** Audio sync starts automatically when mirroring begins, with its state kept in sync between the Top Bar (`Alt+M`) and the audio control card.
- **WinHTTP In-App Auto-Updater:** Since `v5.0.0`, official release updates are checked for and installed automatically inside the app via native WinHTTP.

---

## Upgrade Guide (`v5.0.0` / `v5.0.1` / `v4.0.0` -> `v5.0.2`)

> [!NOTE]
> - **`v5.0.0` / `v5.0.1` users:** Click **Check for Updates** inside the app to move to **`v5.0.2`**, or download `iPhone-Link-v5.0.2-Setup.exe` again.
> - **`v4.0.0` users (one-time `1x` manual upgrade):** Close **iPhone Link `v4.0.0`**, then run **`iPhone-Link-v5.0.2-Setup.exe`** (recommended) or extract **`iPhone-Link-Win64-Native-Rust-v5.0.2.zip`** into a clean folder. Your existing settings & PIN are migrated automatically.

---

## Compatibility

| Platform | Support | Honest Notes |
|---|---|---|
| **iPhone / iPad (`iOS 27+`)** | **Full USB & Wi-Fi 60 FPS + Full Control** | **Physically tested on iPhone 17 Pro (`iOS 27.2`) & iPhone 11 Pro Max (`iOS 27.2.1`)** - USB Zero-Copy HEVC, Python-free 60fps Wi-Fi, `0 px` black bar, mouse, keyboard, trackpad `30%-200%`, Stealth Dim, OCR, & DPAPI Unlock PIN |
| **iPhone / iPad (`iOS 17-26`)** | **AirPlay H.264 (View & Audio Only)** | HD screen display + audio on the PC over local Wi-Fi (AirPlay Receiver); **no PC mouse/keyboard control** because Apple restricts CoreDevice DisplayService to iOS 27+ |
| **Windows 11 (64-bit)** | **Full** | Native `DWMSBT_TRANSIENTWINDOW` Frosted Acrylic + built-in HEVC |
| **Windows 10 (64-bit)** | **Full** | `Setup.exe` bundles the **HEVC Video Extension** & **Apple USB Driver** offline; **Portable ZIP** users without the HEVC codec can choose to install HEVC for free or use **AirPlay (H.264)** via an honest Decision Card |

---

## Download & Installation

Download the official **`v5.0.2`** release assets from the [GitHub Releases](https://github.com/kelvindaniyar/iphone-link/releases/tag/v5.0.2) page:

1. **`iPhone-Link-v5.0.2-Setup.exe`** *(1-Click Offline Installer - Recommended, `51.67 MB` / `54,178,170 B`)*
   - Contains `iPhone Link.exe` (Zero-WebView2, `18.86 MB` / `19,773,440 B`), `zlaac.dll`, `playfair.dll`, **Apple Mobile Device Support (`AppleMobileDeviceSupport64.msi`)**, and the **Microsoft HEVC Video Extension**.
2. **`iPhone-Link-Win64-Native-Rust-v5.0.2.zip`** *(Portable ZIP - 10 Clean Files, `9.31 MB` / `9,763,611 B`)*
   - Contains `iPhone Link.exe`, `zlaac.dll`, `playfair.dll`, icon assets, `README.md`, `LICENSE`, `Create-Desktop-Shortcut.bat`, and `Uninstall-iPhone-Link.bat` (`0` `WebView2Loader.dll`).
   - Extract to a new folder, then double-click **`iPhone Link.exe`**.

*(Official SHA-256 verification values for all three release files are listed on the **GitHub Releases v5.0.2** page and the official website **https://kelvindaniyar.github.io/iphone-link/**.)*

---

## Support This Project & Attribution

<div align="center">

<p>If <strong>iPhone Link v5.0.2</strong> helps your workflow, please consider supporting the project's continued development:</p>

<p>
  <a href="https://saweria.co/kelvindaniyar"><img src="https://img.shields.io/badge/Support_on_Saweria-F59E0B?style=for-the-badge&logo=buymeacoffee&logoColor=white" alt="Support on Saweria"></a>
</p>

</div>

- **Creator & Maintainer:** [**Kelvin Daniyar (`@kelvindaniyar`)**](https://github.com/kelvindaniyar) | [Official Website](https://kelvindaniyar.github.io/iphone-link/) | [Instagram](https://www.instagram.com/kelvin.daniyar/) | [TikTok](https://www.tiktok.com/@kelvindaniyar) | [Saweria](https://saweria.co/kelvindaniyar)
- **Upstream & Open-Source Credits (GPL-3.0):**
  - [`teyboxv1/pane-iphone-mirror-windows`](https://github.com/teyboxv1/pane-iphone-mirror-windows) - Original architecture of the Windows mirroring project.
  - [`jkcoxson/idevice`](https://github.com/jkcoxson/idevice) - Reference for the Rust iOS device ecosystem & RemoteXPC/USBMuxD.
  - [`doronz88/pymobiledevice3`](https://github.com/doronz88/pymobiledevice3) - Reference for the iOS RemoteXPC, USBMuxD, Lockdown, & HID protocols.
- **License:** Released under the **GNU General Public License v3.0 ([LICENSE](LICENSE))**.
