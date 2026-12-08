# iPhone Link for macOS (stage one)

A small macOS app that mirrors a USB-connected iPhone's screen in a window.
Click and drag on the picture to touch the phone. Typed text goes to the phone
as a hardware keyboard.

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

Then plug in the iPhone with a USB cable and unlock it. The window says
"Plug in and unlock your iPhone" until usbmuxd reports a USB device. Then it
shows the connection steps, and after that the phone's screen.

- The Mac must trust the iPhone. If the window says that pairing failed, open
  Finder, select the iPhone in the sidebar, tap **Trust** on the phone, then
  unplug and plug it in again.
- iOS 17 or later is needed for the CoreDevice screen stream, the same as on
  Windows.
- To see what the device code is doing, run from a terminal. Errors are
  printed to stderr.

## Wi-Fi

Mirroring over Wi-Fi uses the same RemotePairing code as the Windows app.

1. Mirror once over the cable. The first time a phone is mirrored over USB,
   iPhone Link pairs it for Wi-Fi in the background (the same as on Windows).
   "Set up Wi-Fi" in the Wi-Fi bar does the same on demand.
2. Choose **Wi-Fi**. The app finds the phone with mDNS
   (`_remotepairing._tcp`), with the address macOS's usbmuxd knows, or with
   the last address it used. To connect through Tailscale or a VPN, type the
   phone's address (an IP or a host name) and press **Connect**.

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
same jitter buffer and volume ramp as Windows. "Sound on this Mac" turns it off
(the phone keeps its sound; this restarts the session), and Mute and the slider
act at once.

## What works in stage one

- Finds the first USB iPhone through the system usbmuxd (`/var/run/usbmuxd`).
- Starts the CoreDevice screen stream with
  `mirror::start_real_physical_usb_screen`. It reconnects after the stream
  ends or the cable is replugged.
- Gets HEVC access units through the existing `mirror::register_native_video_sink`
  hook. It builds a `VTDecompressionSession` from the VPS/SPS/PPS that come
  before every key frame, decodes to BGRA, cuts off the coded padding and shows
  the frame scaled to fit the window.
- Turns a left-button press, drag and release on the picture into one touch
  with `hid::dispatch_physical_touch`. Coordinates go from 0 to 65535 and keep
  the picture's aspect ratio. A press on the black bars is ignored.
- Sends typed characters, Backspace, Delete, Escape and the arrow keys as
  HID keyboard input. Cmd and Ctrl shortcuts stay with the Mac.

## Not done yet

- AirPlay, OCR, tray, updater, recording and the Developer page.
- Auto-rotate. The picture is shown the way the phone sends it, which is always
  portrait. Landscape apps appear sideways, and touch still lines up with what
  you see.
- Scroll wheel, pinch, and Home/App Switcher buttons.
- An app bundle, an icon and code signing. It runs as a plain binary.

## Status of testing

This crate was written on Linux. It was checked with
`cargo check --target aarch64-apple-darwin`, and the pure-Rust parts (Annex-B
parsing, aspect fit, touch mapping, crop, BGRA to RGBA) have unit tests. These
run on any host with `cargo test -p iphone-link-mac`.

None of it has run on a real Mac with a real iPhone yet. The parts most likely
to need fixes on the first run are:

- the VideoToolbox session setup in `src/vt_decoder.rs`,
- whether macOS's own CoreDevice services allow a second CoreDeviceProxy
  tunnel while they are running,
- the Developer Disk Image step, if the phone does not have one mounted yet.
