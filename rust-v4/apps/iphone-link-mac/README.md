# iPhone Link for macOS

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
  once. **Rotate** turns the picture by hand (auto-rotate then leaves it alone
  for a while, as on Windows), and **Auto** turns auto-rotate off.
- **Touch.** A left-button press, drag and release on the picture is one
  finger (`hid::dispatch_physical_touch`). Points are mapped back through the
  rotation, so touch lines up with what you see in portrait and landscape. A
  press on the black bars is ignored.
- **Scrolling.** The scroll wheel and two-finger trackpad scrolling put a
  finger down under the pointer and move it with the scroll, so the page
  follows the way it follows a finger. The finger lifts after a short pause
  and iOS adds its own momentum. Long scrolls lift at the edge and start
  again.
- **Buttons.** Home, Apps (App Switcher: Home pressed twice, as on Windows),
  Lock, Vol - and Vol +.
- **Keyboard.** Keys go to the phone as a hardware keyboard. Command, Option,
  Control and Shift go straight through, so shortcuts such as Cmd+Space, Cmd+C/V/Z and
  Option+arrows work as they do with a keyboard on the iPhone. Cmd+Q and
  Cmd+W stay with the Mac and quit the app. Click the picture to
  give it the keyboard back after typing in the address field.

## Not done yet

- AirPlay, OCR, tray, updater, recording and the Developer page.
- Pinch (there is no second finger in the HID touch path).
- An app bundle, an icon and code signing. It runs as a plain binary.

## Status of testing

This crate was written on Linux. It was checked with
`cargo check --target aarch64-apple-darwin`, and the pure-Rust parts (Annex-B
parsing, aspect fit, touch mapping through each rotation, crop, rotated BGRA to
RGBA, key mapping, scroll gestures, the connection plan and settings) have
unit tests. These
run on any host with `cargo test -p iphone-link-mac`.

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
  window sees them.
