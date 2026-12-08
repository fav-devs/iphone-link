# iPhone Link for Mac (native)

The native Mac app: SwiftUI with Liquid Glass on macOS 26, on top of the
same Rust engine as the other apps. It mirrors an iPhone over a USB cable or
Wi-Fi, plays its sound, and drives it with the mouse, trackpad and keyboard.

- **Swift** (this folder) draws everything: the window and its Liquid Glass
  toolbar, the launch screen with device cards, the floating glass dock of
  phone buttons, the Device menu, and a standard Settings window.
- **Rust** (`../iphone-link-mac-core`, a static library) does everything
  else, shared with the Slint Mac app and the Windows app: finding iPhones
  over USB and Wi-Fi (including a typed LAN or Tailscale address), pairing,
  the mirroring session, HEVC decoding with VideoToolbox, sound, touch,
  scroll, keyboard, buttons, auto-rotate, screenshots, recording, the
  Developer tools and the MCP server for AI agents.

The video is not copied on the CPU. VideoToolbox decodes into IOSurface-backed
buffers, Swift puts them on a Core Animation layer, and the GPU turns and
scales them.

## Build

Needs macOS 26 or later, Xcode 26 or later, Rust (<https://rustup.rs>) and
XcodeGen (`brew install xcodegen`).

```sh
cd rust-v4/apps/iphone-link-mac-swift
./build.sh                 # builds "iPhone Link.app" for this Mac
open "../../target/native/iPhone Link.app"
```

- `./build.sh --universal` builds for Apple silicon and Intel.
- `./build.sh --open` makes the Xcode project and opens it, to build and run
  from Xcode (⌘R). Xcode builds the Rust engine first with `build-core.sh`.
- To see the engine's log, run the binary from a terminal:
  `"../../target/native/iPhone Link.app/Contents/MacOS/iPhone Link"`.

`iPhoneLink.xcodeproj` is generated from `project.yml`; do not edit it by hand.

## Use

1. Plug the iPhone in and unlock it. It connects on its own and the window
   becomes the phone's screen, sized to fit it (tall for portrait, wide for
   landscape apps).
2. Click to tap, drag to swipe, and scroll with the trackpad or wheel. Type
   with the Mac keyboard while the picture has focus. Command shortcuts go to
   the iPhone, except Quit, Close, Hide, Settings and the Device menu.
3. Move the pointer to the bottom of the picture for the glass dock: volume,
   Home, App Switcher, Control Center and Lock. The toolbar has Home, App
   Switcher, Rotate, Screenshot, Record and a menu with the rest.
4. For Wi-Fi, pick Wi-Fi on the launch screen and press **Set Up Wi-Fi over
   USB** once with the cable in. After that you can unplug. To reach the
   iPhone through Tailscale or a VPN, type its address and press Connect.

Device menu shortcuts (Shift-Command, so plain Command keys reach the phone):

| Action | Shortcut |
| --- | --- |
| Home | ⇧⌘H |
| App Switcher | ⇧⌘A |
| Lock Screen | ⇧⌘L |
| Rotate right / portrait-landscape | ⇧⌘→ / ⇧⌘← |
| Paste to iPhone (types the clipboard) | ⇧⌘V |
| Screenshot / Record | ⇧⌘S / ⇧⌘R |
| Start / Stop mirroring | ⇧⌘↩ / ⇧⌘. |

Screenshots go to `~/Pictures/iPhone Link`, recordings to `~/Movies/iPhone Link`.

### AI agents (MCP)

Settings → Developer has the MCP server (on `127.0.0.1:8765`, on by default),
the Tailscale option (agents on your tailnet, with a token) and **Copy Setup
Command**, which gives a line like:

```sh
claude mcp add --transport http iphone http://127.0.0.1:8765/mcp
```

## Settings

The engine keeps its settings in
`~/Library/Application Support/iPhone Link/mac_settings.json`, the same file
as the Slint Mac app, so switching between the two keeps them.

If the picture ever shows upside down on your Mac, run this, then reopen the
app (and please report it):

```sh
defaults write io.github.fav-devs.iphone-link FlipVideo -bool YES
```

## How it fits together

| Swift | Rust (`iphone-link-mac-core`) |
| --- | --- |
| `Core/Core.swift`: engine state, commands, window sizing | `engine.rs`: supervisor, video thread, input, settings, commands |
| `Views/VideoSurfaceView.swift`: layer, mouse, scroll, keys | `ffi.rs` / `include/IPhoneLinkCore.h`: the C interface |
| `Views/LaunchView.swift`, `MirrorView.swift`, `MainView.swift` | `../iphone-link-mac/src/*`: session, plan, keys, scroll, decoder (shared by path) |
| `Views/SettingsView.swift`, `DeveloperSettings.swift` | `../iphone-link-desktop/src/agent_api.rs`: MCP and `/api/dev` |

The engine sends JSON events (`state`, `settings`, `status`, `notice`, ...)
and decoded frames through two callbacks; Swift sends JSON commands
(`{"cmd": "start"}`, `{"cmd": "set", "key": "volume", "value": 40}`, ...).
The command list is in `engine.rs` (`Engine::command`).

## Status

This app was written without a Mac. The Rust engine was built for
`aarch64-apple-darwin` and its tests pass (`cargo test -p iphone-link-mac-core`),
but the Swift code has not been compiled or run yet. Expect a few compile
fixes on the first Xcode build, and check on a real iPhone: the picture's
orientation and crop, touch and scroll directions, keyboard focus, window
sizing, and sound.
