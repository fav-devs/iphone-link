# iPhone Link for macOS

> There is also a **native SwiftUI app** with Liquid Glass, using the same
> engine: see [`../iphone-link-mac-swift`](../iphone-link-mac-swift/README.md).
> This one draws the Windows app's window with Slint.

A macOS app that mirrors an iPhone's screen in a window, over a USB cable or
Wi-Fi, plays its sound, and drives it with the mouse, trackpad and keyboard.

It uses the same device code as the Windows app (`crates/iphone-link-apple`:
usbmuxd, the CoreDevice tunnel, the DisplayService HEVC stream and HID input).
It decodes the video with VideoToolbox and draws the window with Slint.

## Build and run

On a Mac with Xcode or the Command Line Tools (`xcode-select --install`) and
Rust (<https://rustup.rs>):

```sh
cd rust-v4
cargo run -p iphone-link-mac --release
```

Then plug in the iPhone with a USB cable and unlock it. The launch screen says
"Plug in a cable" until usbmuxd reports a USB device. Then it connects on its
own (Start mirroring does the same after Stop), shows the connection steps,
and after that the phone's screen.

- The Mac must trust the iPhone. If the window says that pairing failed, open
  Finder, select the iPhone in the sidebar, tap **Trust** on the phone, then
  unplug and plug it in again.
- iOS 17 or later is needed for the CoreDevice screen stream, the same as on
  Windows.
- To see what the device code is doing, run from a terminal. Errors are
  printed to stderr.

## App bundle

```sh
cd rust-v4
apps/iphone-link-mac/bundle.sh              # this Mac's architecture
apps/iphone-link-mac/bundle.sh --universal  # Apple silicon + Intel
open "target/bundle/iPhone Link.app"
```

`bundle.sh` makes `target/bundle/iPhone Link.app`: a release build, an
`Info.plist` with `NSLocalNetworkUsageDescription` and `NSBonjourServices`
(`_remotepairing._tcp`, `_remotepairing-manual-pairing._tcp`,
`_apple-mobdev2._tcp`, `_remoted._tcp`), the icon made from
`apps/iphone-link-desktop/ui/assets/logo.png` with `sips` and `iconutil`, and
an ad-hoc signature (`codesign -s -`). Run as an app, the Local Network
permission belongs to iPhone Link instead of Terminal. To read its log, start
the binary inside it from Terminal:
`"target/bundle/iPhone Link.app/Contents/MacOS/iphone-link-mac"`.

The logo is 128x128, so the large icon sizes are scaled up and look soft.

## Wi-Fi

Mirroring over Wi-Fi uses the same RemotePairing code as the Windows app.

1. Mirror once over the cable. The first time a phone is mirrored over USB,
   iPhone Link pairs it for Wi-Fi in the background (the same as on Windows).
   **Set up Wi-Fi** (Settings > Connect) does the same on demand.
2. Choose **Wi-Fi** (on the launch screen or in Settings > Connect). The app
   finds the phone with mDNS (`_remotepairing._tcp`), with the address
   macOS's usbmuxd knows, or with the last address it used. To connect
   through Tailscale or a VPN, type the phone's address (an IP or a host
   name) in Settings > Connect and press **Connect**.

macOS asks once for permission to find devices on the local network. Allow it
(System Settings > Privacy & Security > Local Network), or discovery finds
nothing. When the app runs from Terminal, the permission belongs to Terminal.

Pair records, the Wi-Fi state and settings live in
`~/Library/Application Support/iPhone Link`. Wi-Fi pair records are also
written to `~/.pymobiledevice3`, as on Windows.

## Sound

The phone's sound plays on the Mac (iOS 27 sends it with the screen stream as
AAC-ELD). It is decoded with AudioToolbox's `AudioConverter` and played with an
`AudioQueue` (`crates/iphone-link-apple/src/airplay/mac_audio.rs`), with the
same jitter buffer and volume ramp as Windows. Settings > Audio chooses this
Mac or the iPhone (switching restarts the session); mute, volume, buffer and
lip sync act at once.

## The window

The Mac app uses the Windows app's window as is:
`apps/iphone-link-desktop/ui/main_window.slint`, compiled by this crate's
`build.rs`. The Mac turns on its `host-video` property, which changes three
things and nothing on Windows:

- the window gets a normal macOS title bar and an opaque background (Windows
  draws a frameless, see-through window over DirectComposition and acrylic),
- the video is a Slint `Image` in the video hole (`video-hole-*`, worked out
  in `src/ui_model.rs` from the window size, as `native_ui.rs` does on
  Windows),
- touch, scrolling and the keyboard on the video come to this app through
  `host-video-pointer`, `host-video-scroll` and `host-video-key`.

Wired on the Mac: the launch screen (device cards, Cable / Wi-Fi, Start,
Try again, Dismiss), the top bar (Stop, mute, rotate, full screen, settings),
the quick nav (Back, Home, App Switcher, swipe right), and in Settings:
Controls (mute, volume, rotate, auto-rotate, trackpad speed, hardware keys),
Display (theme, auto-rotate, window size), Audio (this Mac / iPhone, volume,
buffer, lip sync), Input (trackpad speed, paste the Mac clipboard as typing),
iPhone (wake, lock), Connect (Cable / Wi-Fi, typed address, set up Wi-Fi,
scan, diagnostics, copy log) and About.

Not on the Mac (the controls are there but do nothing, or switch back off):
immersive mirroring, phone window, zoom to fill, edge crop, fit modes other
than fit, Bluetooth audio, AirPlay, OCR and link grabbing, stealth, unlock
PIN, the updater, driver repair, the tray.

## Mirroring

- Finds USB iPhones through the system usbmuxd (`/var/run/usbmuxd`) and starts
  the CoreDevice screen stream (`mirror::start_real_physical_usb_screen`, or
  the Wi-Fi variant). It reconnects after the stream ends or the cable is
  replugged.
- Gets HEVC access units through `mirror::register_native_video_sink`. It
  builds a `VTDecompressionSession` from the VPS/SPS/PPS that come before every
  key frame, decodes to BGRA, cuts off the coded padding and shows the frame
  scaled to fit the window.
- **Auto-rotate** (`src/video.rs`). About twice a second the decoded picture
  is sampled onto the same 120x260 grid the Windows app uses, and the shared
  `HevcAutoRotateTracker` (`crates/iphone-link-video`) decides whether a
  landscape app is showing. The picture is then turned upright and the window
  swaps its width and height. Home and App Switcher go back to portrait at
  once. The rotate button turns the picture by hand (auto-rotate then leaves
  it alone for a while, as on Windows), and Auto-rotate in Settings turns it
  off.
- **Touch.** A left-button press, drag and release on the picture is one
  finger (`hid::dispatch_physical_touch`). Points are mapped back through the
  rotation, so touch lines up with what you see in portrait and landscape. A
  press on the black bars is ignored.
- **Scrolling.** The scroll wheel and two-finger trackpad scrolling put a
  finger down under the pointer and move it with the scroll, so the page
  follows the way it follows a finger. The finger lifts after a short pause
  and iOS adds its own momentum. Long scrolls lift at the edge and start
  again.
- **Buttons.** Back, Home, App Switcher (Home pressed twice, as on Windows)
  and swipe right in the quick nav; Alerts, Control Center, Lock, Mute and
  volume in Settings > Controls; wake and lock in Settings > iPhone.
- **Keyboard.** Keys go to the phone as a hardware keyboard. Command, Option,
  Control and Shift go straight through, so shortcuts such as Cmd+Space, Cmd+C/V/Z and
  Option+arrows work as they do with a keyboard on the iPhone. Cmd+Q and
  Cmd+W stay with the Mac and quit the app. Click the picture to give it the
  keyboard back after typing in a text field.

## Developer page and agents (MCP)

Settings > Developer works as on Windows, through the shared `devtools`,
`recorder`, `wda_agent` and `motion` code (a live mirroring session is
needed): screenshot (saved to `~/Pictures/iPhone Link`), screen recording
(MP4 without re-encoding, to `~/Movies/iPhone Link`), rotate, simulated
location, open an app, the iPhone's live system log with a filter,
WebDriverAgent, and the Link Motion sensors.

The agent harness is the Windows app's `agent_api.rs`, built into this app
unchanged (`#[path]` in `src/main.rs`) with a small HTTP server of its own
(`src/server_v4.rs`, `src/agent_server.rs`). It listens on
`127.0.0.1:8765`:

```sh
claude mcp add --transport http iphone http://127.0.0.1:8765/mcp
```

"Tailscale access" on the Developer page also listens on this Mac's
Tailscale address, where every request needs the token; "Copy setup" copies
the `claude mcp add` line with it. The token is kept in
`mac_settings.json`.

On the Mac `describe_screen` has no OCR (the Windows app uses Windows OCR).
Without WebDriverAgent it returns the screenshot and no text elements; with
WebDriverAgent running (USB) it lists the accessibility tree as on Windows.

## Not done yet

- AirPlay, OCR, tray and updater (see "The window" for the controls that do
  nothing on the Mac).
- 3D tilt (it needs the Windows DirectComposition video layer). The Link
  Motion sensors work.
- Pinch (there is no second finger in the HID touch path).

## Status of testing

This crate was written on Linux. It was checked with
`cargo check --target aarch64-apple-darwin` and `x86_64-apple-darwin`, and the
pure-Rust parts (Annex-B parsing, aspect fit, touch mapping through each
rotation, crop, rotated BGRA to RGBA, key mapping, scroll gestures, the
connection plan, settings, the window model, HTTP parsing and PNG decoding)
have unit tests. These run on any host with `cargo test -p iphone-link-mac`.
`bundle.sh` was only run with stand-ins for the macOS tools.

None of it has run on a real Mac with a real iPhone yet. The parts most likely
to need fixes on the first run are:

- the VideoToolbox session setup in `src/vt_decoder.rs`,
- whether macOS's own CoreDevice services allow a second CoreDeviceProxy
  tunnel while they are running,
- the Developer Disk Image step, if the phone does not have one mounted yet,
- the AudioToolbox AAC-ELD decoder setup in `airplay/mac_audio.rs`,
- the direction of auto-rotate (it turns landscape pictures 270 degrees, as
  the Windows app does) and of trackpad scrolling,
- Cmd+H and Cmd+Q, which the default macOS app menu may take before the
  window sees them,
- the shared window on the Mac: its size and layout in a framed window, the
  video hole lining up with the picture, and drawing speed (Slint's software
  renderer scales every frame on the CPU).
