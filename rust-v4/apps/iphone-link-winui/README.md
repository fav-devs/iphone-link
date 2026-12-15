# iPhone Link for Windows (WinUI 3)

A WinUI 3 version of the Windows app. It has the Windows 11 frame (Mica and
the system title bar) around the custom UI's own layout and look:

- the blue accent `#007CF7` and the Outfit typeface throughout
- the home screen: the iPhone mockup with its gradient screen, the play
  button, the connect steps (Pair, Prepare, Start video) and the floating dock
  with the device picker and the Cable / Wi-Fi switch
- errors on the phone screen, with Copy log and Dismiss
- the status pill with its coloured dot in the title bar
- Settings as the drawer on the right with its icon rail (Controls,
  Display, Audio, Input, iPhone, Connect, Developer, About), control tiles,
  pill sliders and segmented switches
- the iPhone in its bezel while mirroring, 3D tilt, and the floating dock of
  phone buttons

It has two parts:

- **C#** (this folder) draws the windows: the home screen, the stage with
  the video, the toolbar and menus, and the Settings drawer.
- **Rust** (`../iphone-link-win-core`, built as `iphone_link_win_core.dll`)
  is the Slint Windows app's own engine, compiled from
  `../iphone-link-desktop/src` without Slint: the in-process API, finding and
  pairing iPhones over USB and Wi-Fi, Media Foundation decoding into Direct3D 11,
  sound, touch, scroll, keyboard, auto-rotate, copy text, copy link,
  screenshots, recording, the Developer tools and the MCP server for AI agents.

The video is not copied through C#. The engine renders into a DXGI swap
chain that the app puts in a `SwapChainPanel`, sized to the screen's pixels.
Touch goes back to the engine as a point on the picture.

C# talks to the engine through a few C functions (see
`../iphone-link-win-core/include/IPhoneLinkWinCore.h`): JSON commands in,
JSON events back on one callback. Any route of the Windows app's API works
through the `api` command, so the two apps share their settings file.

## Build

Needs Windows 10 (1809) or later, Rust (<https://rustup.rs>), the .NET 10 SDK
and Visual Studio 2022's C++ build tools (for the Rust MSVC target).

```powershell
cd rust-v4/apps/iphone-link-winui
./build.ps1                  # x64, Release
./build.ps1 -Platform ARM64
./build.ps1 -Zip             # also dist/iPhone-Link-WinUI-<platform>-v<version>.zip
./build.ps1 -Installer       # also dist/iPhone-Link-WinUI-<platform>-v<version>-Installer.exe
```

The app is in `bin/publish/<platform>`: `iPhoneLink.exe` with the engine,
`zlaac.dll` and `playfair.dll` (AirPlay sound) and `web/`. It is unpackaged
and self-contained, so the folder runs as it is, with no .NET or Windows App
SDK to install.

`-Installer` wraps that folder in an installer with Inno Setup 6.3 or later
(`installer/iPhoneLink.iss`). It installs to Program Files with a Start menu
shortcut and an uninstaller, and a newer installer updates the installed copy.
Settings and pairing records stay in `%LOCALAPPDATA%\iPhoneLink`. It is named
`...-Installer.exe`, not `...-Setup.exe`, because the original Windows app's
updater (5.1.0 and earlier) takes any release file with "setup" in its name as
its own update.

To work on it in Visual Studio, run `./build.ps1` once (it puts the engine in
`native/<platform>`), then open `IPhoneLink.WinUI.csproj`.

The **WinUI build** workflow (`.github/workflows/winui-build.yml`) builds it
for x64 and ARM64 on every push to this branch and to main, and keeps the zips
and installers. On a `v*` tag it also adds them to the tag's release.

## Using it

- **Start**: pick the iPhone in the dock, Cable or Wi-Fi, then the play
  button. An iPhone seen only over Wi-Fi (or only on the cable) switches the
  dock to that connection. Wi-Fi
  needs Set up Wi-Fi once with the cable plugged in; after that the iPhone
  shows up on the same network, or type its address (a LAN, VPN or Tailscale
  IP).
- **Control**: click, drag and scroll on the picture. Click it, then type;
  Alt shortcuts are listed in Settings > Input. F11 is full screen.
- **Dock**: back, Home, open apps, rotate, the iPhone's keyboard, lock.
- **Turn it round**: drag the space around the iPhone (or its frame) to turn
  it and see its sides and back; it settles on the front or the back.
  Double-click to bring the front back.
- **Toolbar**: screenshot, record, copy the text on the screen, more (paste,
  copy link, dim the iPhone, wake and unlock, mute, keep on top), stop.
- **AirPlay**: for iOS before 27, Mirror over AirPlay instead (view and sound
  only).
- **Live output** (Settings > Developer): the mirrored video over a local
  WebSocket for a web page on this PC, as in the Slint app. Copy link gives
  the page its address and key.
- Screenshots go to `Pictures\iPhone Link`, recordings to `Videos\iPhone Link`.

## Status

Both the engine and the C# app compile in CI for x64 and ARM64. Neither has
been tried on a PC with an iPhone yet.

The engine crate runs the Slint app's tests too, as it compiles the same
sources. On a GitHub runner (no iPhone, no HEVC decoder, no sound device)
the Slint app's own crate fails 19 of them. The engine fails the same ones,
apart from the Slint-only UI tests, plus
`test_tahap278_three_consecutive_airplay_reconnects_zero_pre_decoder_packet_loss`,
which counts DirectComposition commits. The WinUI build makes none, as the
SwapChainPanel presents the swap chain itself. The CI workflow runs both
suites so the difference stays visible.

Check on a real PC:

- the video shows, sharp, at 100% and 150% display scale, and in full screen
- a click lands where it should, in portrait, landscape and with edge crop
- typing, Alt shortcuts and Ctrl+V reach the iPhone; Tab does not move focus
- the tilt turns the right way (flip the signs in `HomePage.OnRendering` if not)
- Wi-Fi, AirPlay, sound, copy text, copy link, recording
- Repair the Apple driver (it starts `iPhoneLink.exe --repair-amds-elevated`)

The Slint app (`../iphone-link-desktop`) stays as it is; both read the same
settings.
