<div align="center">

<img src="assets/logo.svg" alt="iPhone Link logo" width="96" height="96">

<h1>iPhone Link</h1>

<p><strong>Mirror and control your iPhone from a Windows PC or a Mac, and let an AI agent use it.</strong><br>
A redesigned, English-only fork maintained by <a href="https://github.com/fav-devs">Favour (fav-devs)</a>.</p>

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-4C8DFF?style=flat-square" alt="License GPL-3.0"></a>
  <img src="https://img.shields.io/badge/Windows-10_%26_11_(64--bit)-0F1218?style=flat-square" alt="Windows 10 and 11, 64-bit">
  <img src="https://img.shields.io/badge/macOS-26-0F1218?style=flat-square" alt="macOS 26">
  <img src="https://img.shields.io/badge/AI-MCP_server-4C8DFF?style=flat-square" alt="MCP server for AI agents">
  <img src="https://img.shields.io/badge/Built_with-Rust_%2B_Slint_%2F_SwiftUI-0F1218?style=flat-square" alt="Built with Rust, Slint and SwiftUI">
</p>

</div>

![iPhone Link: home screen, mirroring and the Controls panel](assets/screenshots/overview.png)

<sub>Screenshots are renders of the app's interface. The blue gradient stands in for the iPhone's screen.</sub>

## What this fork changes

- **English everywhere.** The app, its messages, the docs and the code comments.
- **A new interface.**
  - Home screen: a phone shows where the mirror will appear, with Start on its screen and a dock for the device picker and cable / Wi-Fi.
  - Settings: a side rail of pages, opening on a Controls page with the switches you use while mirroring.
  - While mirroring: a thumb dock at the bottom with iPhone navigation, session buttons and Stop.
  - Labels in sentence case.
- **Immersive mirroring** (optional). Hides the bars so the video fills the window; controls float in and out when you move to the top or bottom edge.
- **Zoom to fill** (optional). In landscape, crops the black side bars around 16:9 video, so YouTube and the like fill the window or a 16:9 monitor.
- **New connecting and error screens.**
  - Connecting: a step tracker (pair, prepare, start video), and numbered AirPlay instructions.
  - Errors: shown on the home phone, with "Try again" and "Copy log".
- **A new logo.**

## Screenshots

| Connecting | Light theme |
|:---:|:---:|
| ![Connecting to an iPhone over USB, with the step tracker](assets/screenshots/connecting.png) | ![Home screen in the light theme](assets/screenshots/home-light.png) |

**Immersive mirroring in landscape**

![Immersive mirroring in a landscape window, with the floating controls](assets/screenshots/immersive.png)

## iPhone Link for Mac

A native SwiftUI app (Liquid Glass) on the same Rust engine mirrors the iPhone over USB or Wi-Fi at up to 60 fps. Controls and settings live in a panel on the right of the window, not in pop-ups. Build it with `rust-v4/apps/iphone-link-mac-swift/build.sh` (see its README).

| Controls | Settings |
|:---:|:---:|
| ![iPhone Link for Mac: mirrored iPhone and the Controls panel](assets/screenshots/mac-controls.png) | ![iPhone Link for Mac: mirrored iPhone and the Window settings](assets/screenshots/mac-settings.png) |

**3D tilt that follows the real iPhone** (the Link Motion companion app, opened on the phone by an AI agent through the app's MCP server):

![iPhone Link for Mac: the Link Motion app mirrored and tilted with the phone](assets/screenshots/mac-link-motion.png)

## Features

**Mirror and control**
- **iOS 27 and later:** USB and Wi-Fi mirroring at up to 60 fps (HEVC), with mouse, keyboard and trackpad control.
- **iOS 17 to 26:** AirPlay mirroring (H.264) with sound, on Windows. View only: Apple doesn't allow PC control on these versions.
- **Wi-Fi without setup steps:** the first USB session creates the Wi-Fi pairing record, so you can unplug afterwards. A typed LAN, Tailscale or VPN address reaches the iPhone from anywhere.
- **Auto-rotate:** follows the iPhone between portrait and landscape, including games and full-screen video.
- **Sound:** the iPhone's audio plays on the PC or Mac.
- **Display:** fit modes, zoom to fill, edge crop, immersive mode, and a Phone style (a bezel floating on the desktop).
- **Keyboard:** Ctrl+key sends Cmd+key and Alt+key sends Option+key on Windows; on the Mac, Command shortcuts go straight to the iPhone.
- **Shortcuts (Windows):** Alt+V pastes PC text, Alt+C copies on-screen text (OCR), Alt+D dims the iPhone screen, Alt+L locks it, Alt+U unlocks with a stored PIN, Alt+M mutes.
- **Privacy screen:** dim the iPhone's own screen while you keep using it here, by hand or whenever mirroring starts.
- **Capture:** screenshots, screen recording, copy the text on the screen, grab a link.

**iPhone Link for Mac**
- A native SwiftUI app with Liquid Glass, on the same Rust engine as the Windows app.
- Controls and settings sit in a panel on the right of the window, not in pop-ups: button tiles, picture and tilt switches, capture tiles.
- VideoToolbox decodes the video and the GPU draws it, with no CPU copy.
- Menu bar item, Device and View menus, Vision-based text recognition, Siri and Shortcuts link grabbing.

**AI agents (MCP)**
- The app runs an MCP server (`http://127.0.0.1:8765/mcp`) so an AI agent can see and operate the iPhone.
- Tools: `screenshot`, `describe_screen`, `find_text`, `tap`, `long_press`, `swipe`, `type_text`, `press_button`, `open_app`, `list_apps`, `list_processes`, `kill_process`, `rotate`, `get_logs`, `get_clipboard`, `set_clipboard`, `set_location`, `clear_location`, `get_sensors`, `wait` and `start_wda`.
- **WebDriverAgent:** with the WDA runner installed (signed with your own Apple ID) and Settings > Developer > Enable UI Automation on, the app starts it by itself a few seconds after mirroring begins. `describe_screen` then returns the real accessibility tree, icons and buttons included, instead of OCR text.
- **Remote agents:** the server can also listen on your Tailscale address, with a bearer token, so an agent on your tailnet can drive the phone.
- Add it to Claude Code with:

  ```sh
  claude mcp add --transport http iphone http://127.0.0.1:8765/mcp
  ```

**Live output (browser, OBS, web pages)**
- Off by default. Turned on (Windows: Developer page; Mac: Settings → Developer), the mirrored video is passed on as it arrives, without re-encoding, on this computer only.
- **Copy link** gives `http://127.0.0.1:8766/?key=…`: open it in Chrome or Edge to see the phone full window (double-click for full screen), or add it to OBS as a browser source (`&bg=transparent` leaves it clear around the phone). The WinUI app's **Open in browser** opens it. Over cable and Wi-Fi the video is HEVC, which the browser decodes only with the PC's hardware decoder; AirPlay is H.264.
- A page of your own connects to `ws://127.0.0.1:8766/live?key=…` (same key) and decodes it with WebCodecs, to show the iPhone inside its own layout, such as a slide deck. The first message is a JSON `config` (codec string, the `avcC`/`hvcC` record as base64, size, and the stream's cropping window, which a WebCodecs decoder already applies), then one binary message per frame: `[flags u8: bit 0 keyframe, bit 1 catch-up][timestamp µs u64 BE][length-prefixed NAL units]`; a `state` message says whether the phone is mirroring. A page joining mid-stream gets the last keyframe and the frames since it first. `GET /status?key=…` answers JSON.
- To try a page without an iPhone: `cargo run -p iphone-link-live --example feed -- phone.h264` plays an H.264 file through it (see the example's comment for the ffmpeg command).

**3D tilt and Link Motion**
- The mirrored phone tilts in 3D, following the mouse or the real iPhone.
- **Link Motion** is a small iPhone app (source in [`ios-companion/`](ios-companion/README.md)) that streams the gyroscope, accelerometer, barometer, compass and battery to the PC or Mac. The app opens it on the phone when mirroring starts. Agents read the same data with `get_sensors`.

**The Mac's Simulator on your iPhone**
- Turn on Share the Simulator in the Mac app's Simulator tab, and the Simulator tab of Link Motion on the iPhone shows a Simulator window and plays your touches and buttons back on it. It is part of the Mac app, not a separate one.

**Developer tools**
- A Developer page with the system log, simulated location, installed apps and processes, and connect-by-IP.

## Compatibility

| Platform | Support |
|---|---|
| iPhone / iPad, iOS 27+ | USB and Wi-Fi, 60 fps, full control |
| iPhone / iPad, iOS 17-26 | AirPlay, view and audio only |
| macOS 26 | Supported (native SwiftUI app); USB and Wi-Fi mirroring |
| Windows 11, 64-bit | Supported |
| Windows 10, 64-bit | Supported; needs the HEVC Video Extension for USB / Wi-Fi mirroring (AirPlay works without it) |

## iPhone Link for Windows (WinUI 3)

A WinUI 3 version of the Windows app on the same engine, for the Windows 11 look: Mica and the system title bar around the original layout. The home screen is the phone canvas with its dock; Settings open in a drawer with a rail (Controls, Display, Audio, Input, iPhone, Connect, Developer, About). The phone is a solid body you can drag to turn round and see its back (double-click to bring it to the front), the video has the phone's rounded corners, and the Developer page can turn on Live output. It is in `rust-v4/apps/iphone-link-winui` (see its README); build it with `build.ps1`. Version 5.1 mirrored an iPhone over Wi-Fi at 60 fps on a Windows 11 PC; the 5.2 build has not been run on a PC yet.

## Building from source

**Windows.** You need Windows 10 or 11 (64-bit) and a stable Rust toolchain for MSVC.

```bash
cd rust-v4
cargo build --release -p iphone-link-desktop
```

The app is `rust-v4/target/release/iphone-link-v4.exe`. AirPlay needs `zlaac.dll` and `playfair.dll` from `rust-v4/bins/` next to it.

Dependencies come from crates.io, except `idevice`, which is in `rust-v4/third_party/idevice` with a few additions (see its `PATCHES.md`).

**Mac.** You need macOS 26, Xcode 26, Rust and XcodeGen.

```bash
cd rust-v4/apps/iphone-link-mac-swift
./build.sh
open "../../target/native/iPhone Link.app"
```

**iPhone apps (Link Motion and the Simulator link).** See [`ios-companion/README.md`](ios-companion/README.md): `xcodegen`, then run the `MotionLink` target on your iPhone with your own team.

**Windows, WinUI 3.** You also need the .NET 10 SDK.

```powershell
cd rust-v4/apps/iphone-link-winui
./build.ps1
```

`./build.ps1 -Installer` also makes the installer (it needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6.3 or later).

GitHub Actions builds the Windows zips: `.github/workflows/windows-build.yml` builds the original app and `.github/workflows/winui-build.yml` builds the WinUI app's zips and installers for x64 and ARM64. Run them by hand from the Actions tab, or push a `v*` tag to attach them to the tag's release.

## Download

Builds are on the [releases page](https://github.com/fav-devs/iphone-link/releases/latest):

| File | What it is |
|---|---|
| `iPhone-Link-Win64-Native-Rust-v<version>.zip` | The Windows app with the original custom UI (x64) |
| `iPhone-Link-WinUI-x64-v<version>-Installer.exe` | The WinUI 3 Windows app's installer, x64 |
| `iPhone-Link-WinUI-ARM64-v<version>-Installer.exe` | The WinUI 3 Windows app's installer, ARM64 |
| `iPhone-Link-WinUI-x64-v<version>.zip` | The WinUI 3 Windows app, x64, portable |
| `iPhone-Link-WinUI-ARM64-v<version>.zip` | The WinUI 3 Windows app, ARM64, portable |
| `iPhone-Link-<version>-mac.zip` | The Mac app |
| `LinkMotion-<version>-unsigned.ipa` | The Link Motion iPhone app |

The WinUI installer is not code-signed, so SmartScreen warns the first time (More info, then Run anyway). The Mac app is not notarized (right-click, then Open, the first time) and the iPhone app is an unsigned IPA you sideload with your own Apple ID. Release 5.2.0 is a Windows release: the Mac app and the iPhone app are the ones in [5.1.0](https://github.com/fav-devs/iphone-link/releases/tag/v5.1.0).

## Status

The Mac app and the Link Motion app have been tested on a Mac and an iPhone 14. The Windows apps build in CI. The WinUI app's 5.1 build mirrored an iPhone over Wi-Fi at 60 fps on a Windows 11 PC; the 5.2 builds (the turnable phone, rounded video and Live output on WinUI) have not been run on a PC yet. Over Wi-Fi, opening apps through the agent can hang on some phones; a restart of the iPhone cleared it for us.

## Credits

- Based on [iPhone Link](https://github.com/kelvindaniyar/iphone-link) by Kelvin Daniyar, released under the GPL-3.0.
- [`teyboxv1/pane-iphone-mirror-windows`](https://github.com/teyboxv1/pane-iphone-mirror-windows): the original Windows mirroring architecture.
- [`jkcoxson/idevice`](https://github.com/jkcoxson/idevice): the Rust iOS device stack (RemoteXPC, usbmuxd).
- [`doronz88/pymobiledevice3`](https://github.com/doronz88/pymobiledevice3): reference for the RemoteXPC, usbmuxd, Lockdown and HID protocols.

## License

[GNU General Public License v3.0](LICENSE). This fork stays under the same license.
