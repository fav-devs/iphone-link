# iPhone Link for Mac (native)

The native Mac app: SwiftUI with Liquid Glass on macOS 26, on top of the
same Rust engine as the other apps. It mirrors an iPhone over a USB cable or
Wi-Fi, plays its sound, and drives it with the mouse, trackpad and keyboard.

- **Swift** (this folder) draws everything: the window and its Liquid Glass
  toolbar, the launch screen with device cards, the floating glass dock of
  phone buttons, the Device and View menus, the menu bar item, a standard
  Settings window, the phone bezel and 3D tilt, and text recognition with
  Apple's Vision framework.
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
3. Move the pointer to the bottom of the picture for the glass dock: Back
   and Forward edge swipes, Home, App Switcher, Lock and a menu with the
   rest. The toolbar has Home, App Switcher, Rotate, Copy Text, Screenshot,
   Record and a menu with everything else.
4. For Wi-Fi, pick Wi-Fi on the launch screen and press **Set Up Wi-Fi over
   USB** once with the cable in. After that you can unplug. To reach the
   iPhone through Tailscale or a VPN, type its address and press Connect.

Device and View menu shortcuts (Shift-Command, so plain Command keys reach
the phone):

| Action | Shortcut |
| --- | --- |
| Home | ⇧⌘H |
| App Switcher | ⇧⌘A |
| Lock Screen | ⇧⌘L |
| Wake & Unlock (types the saved passcode) | ⇧⌘K |
| On-screen keyboard | ⇧⌘T |
| Dim the iPhone's own screen / restore it | ⇧⌘D |
| Rotate right / portrait-landscape | ⇧⌘→ / ⇧⌘← |
| Copy the text on the screen (Vision) | ⇧⌘C |
| Grab a link on the screen | ⇧⌘U |
| Paste the Mac clipboard on the iPhone | ⇧⌘V (or ⌘V on the picture) |
| Screenshot / Record | ⇧⌘S / ⇧⌘R |
| Immersive / Phone style / Zoom to fill | ⇧⌘I / ⇧⌘P / ⇧⌘F |
| Start / Stop mirroring | ⇧⌘↩ / ⇧⌘. |

### More

- **Window styles** (Settings → General, or the View menu): Standard;
  Immersive, without the toolbar; and Phone, a phone with a bezel floating on
  the desktop (drag the bezel to move it; clicks on the clear space around
  it go to whatever is behind). In the two styles without a toolbar, the
  dock's … menu has Standard Window and Stop Mirroring. Zoom to fill and edge cropping
  (0–20 % per edge) work in all of them, and taps still land where you click.
- **3D tilt**: follow the mouse, or follow the iPhone through the Link
  Motion app, which opens on its own when mirroring starts and goes to the
  background once it connects. Recenter from the menu or Settings.
- **Privacy screen** (Settings → iPhone): dim the iPhone's own screen while
  you keep using it here, by hand or whenever mirroring starts.
- **Wake & Unlock**: the passcode is saved in this Mac's login keychain and
  only sent to the iPhone. Because the app is signed ad hoc, macOS may ask
  once per build whether iPhone Link may use it; choose Always Allow.
- **Developer Mode**: Settings → iPhone → Unlock Developer Mode (cable).
- **Siri and Shortcuts** (Settings → Shortcuts): an iPhone Shortcut sends a
  link to `http://<this Mac>:8765/c?u=...` and the Mac copies it. Off until
  you turn it on; other devices on the network only reach this one address.
- **Keyboard**: ⌘V pastes the Mac clipboard (on by default); "Control works
  as Command" sends Control-C and friends as Command for Windows habits
  (Control-Q and Control-W never quit or close the app).
- **Menu bar item** with the common actions; while it is on, closing the
  window keeps the app running.
- **Try Audio Switch** (Settings → Sound) asks the iPhone whether it can
  send its sound to the Mac without AirPlay.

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
| `Views/VideoSurfaceView.swift`: layers, bezel, tilt, mouse, scroll, keys | `ffi.rs` / `include/IPhoneLinkCore.h`: the C interface |
| `Core/TextReader.swift`: Vision text and links (also the agent's `ocr`) | `ocr.rs`: the Vision callback for the agent API |
| `Core/Preferences.swift`: window and keyboard options, keychain passcode | `shortcut.rs`: the Shortcuts bridge's requests |
| `Views/LaunchView.swift`, `MirrorView.swift`, `MainView.swift` | `../iphone-link-mac/src/*`: session, plan, keys, scroll, decoder (shared by path) |
| `Views/SettingsView.swift`, `DeveloperSettings.swift` | `../iphone-link-desktop/src/agent_api.rs`: MCP and `/api/dev` |

The engine sends JSON events (`state`, `settings`, `status`, `notice`, ...)
and decoded frames through two callbacks; Swift sends JSON commands
(`{"cmd": "start"}`, `{"cmd": "set", "key": "volume", "value": 40}`, ...).
The command list is in `engine.rs` (`Engine::command`).

## Status

This app was written without a Mac. The Rust engine is built for
`aarch64-apple-darwin` and its tests pass (`cargo test -p iphone-link-mac-core`).
The Swift code has been checked for syntax and reviewed by hand against the
macOS 26 SDK, but it has not been compiled or run yet. Expect a few compile
fixes on the first Xcode build, then check on a real iPhone:

- the picture's orientation and crop, touch and scroll directions, keyboard
  focus and window sizing;
- 3D tilt: which way it turns, and that clicks still land under the pointer
  while tilted;
- Phone style: the clear window, the shadow and dragging by the bezel;
- Dim iPhone Screen, Wake & Unlock and the on-screen keyboard;
- Copy Text and Grab Link, and a link sent from the Shortcut reaching the
  Mac's clipboard;
- sound.
