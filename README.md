<div align="center">

<img src="assets/logo.svg" alt="iPhone Link logo" width="96" height="96">

<h1>iPhone Link</h1>

<p><strong>Mirror and control your iPhone from a Windows PC.</strong><br>
A redesigned, English-only fork maintained by <a href="https://github.com/fav-devs">Favour (fav-devs)</a>.</p>

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-4C8DFF?style=flat-square" alt="License GPL-3.0"></a>
  <img src="https://img.shields.io/badge/Windows-10_%26_11_(64--bit)-0F1218?style=flat-square" alt="Windows 10 and 11, 64-bit">
  <img src="https://img.shields.io/badge/Built_with-Rust_%2B_Slint-0F1218?style=flat-square" alt="Built with Rust and Slint">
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

- **iOS 27 and later:** USB and Wi-Fi mirroring at up to 60 fps (HEVC), with mouse, keyboard and trackpad control.
- **iOS 17 to 26:** AirPlay mirroring (H.264) with sound. View only: Apple doesn't allow PC control on these versions.
- **Auto-rotate:** follows the iPhone between portrait and landscape, including games and full-screen video.
- **Display:** fit modes and edge crop, plus the optional immersive mode and zoom to fill.
- **Keyboard shortcuts:**
  - Alt+V pastes PC text on the iPhone.
  - Alt+C copies on-screen text to the PC (OCR).
  - Alt+D dims the iPhone screen while it keeps mirroring.
  - Alt+L locks the iPhone.
  - Alt+U unlocks it with a PIN, which is stored encrypted with Windows DPAPI.
  - Alt+M mutes.
- **Audio:** the iPhone's sound plays on the PC, with Bluetooth A2DP as a fallback.

## Compatibility

| Platform | Support |
|---|---|
| iPhone / iPad, iOS 27+ | USB and Wi-Fi, 60 fps, full control |
| iPhone / iPad, iOS 17-26 | AirPlay, view and audio only |
| Windows 11, 64-bit | Supported |
| Windows 10, 64-bit | Supported; needs the HEVC Video Extension for USB / Wi-Fi mirroring (AirPlay works without it) |

## Building from source

You need Windows 10 or 11 (64-bit) and a stable Rust toolchain for MSVC.

```bash
cd rust-v4
cargo build --release -p iphone-link-desktop
```

The app is `rust-v4/target/release/iphone-link-v4.exe`. AirPlay needs `zlaac.dll` and `playfair.dll` from `rust-v4/bins/` next to it.

Dependencies come from crates.io, except `idevice`, which is in `rust-v4/third_party/idevice` with a few additions (see its `PATCHES.md`).

GitHub Actions builds the Windows zip (`.github/workflows/windows-build.yml`): run it by hand from the Actions tab, or push a `v*` tag to attach the zip to a draft release.

## Status

This fork has no release builds yet. The interface changes are new and are still being tested on real devices.

## Credits

- Based on [iPhone Link](https://github.com/kelvindaniyar/iphone-link) by Kelvin Daniyar, released under the GPL-3.0.
- [`teyboxv1/pane-iphone-mirror-windows`](https://github.com/teyboxv1/pane-iphone-mirror-windows): the original Windows mirroring architecture.
- [`jkcoxson/idevice`](https://github.com/jkcoxson/idevice): the Rust iOS device stack (RemoteXPC, usbmuxd).
- [`doronz88/pymobiledevice3`](https://github.com/doronz88/pymobiledevice3): reference for the RemoteXPC, usbmuxd, Lockdown and HID protocols.

## License

[GNU General Public License v3.0](LICENSE). This fork stays under the same license.
