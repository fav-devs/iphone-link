# iPhone Link Motion (companion app)

A small iPhone app that sends the phone's motion sensors to iPhone Link on
Windows. Apple gives a computer no access to the gyroscope, accelerometer,
barometer or compass, so an app on the phone has to read them.

It serves, about 30 times a second:

- attitude (roll, pitch, yaw) and its quaternion
- gravity, rotation rate (gyroscope) and user acceleration
- air pressure and relative altitude (barometer)
- compass heading
- battery level

iPhone Link uses it to tilt the mirrored phone in 3D as you tilt the real one
(Settings → Developer → 3D phone → iPhone motion), and AI agents can read it
with the `get_sensors` MCP tool.

## Build and install (needs a Mac with Xcode 15 or later, iOS 17 or later)

Option A, XcodeGen:

```bash
brew install xcodegen
```

```bash
cd ios-companion && xcodegen && open MotionLink.xcodeproj
```

Option B, by hand: in Xcode, File → New → Project → iOS App, name it
`MotionLink`, interface SwiftUI. Delete the generated `ContentView.swift` and
`MotionLinkApp.swift`, drag in the three Swift files from `MotionLink/`, and add
the keys from `MotionLink/Info.plist` (`NSMotionUsageDescription`,
`NSLocalNetworkUsageDescription`, `NSLocationWhenInUseUsageDescription`) to the
target's Info tab, and under Signing & Capabilities add Background Modes →
Location updates.

Then:

1. Select the project, then the MotionLink target → Signing & Capabilities.
   Pick your team (a free Apple ID works) and change the bundle identifier to
   something unique, e.g. `com.yourname.linkmotion`.
2. Plug the iPhone into the Mac, pick it as the run destination and press Run.
3. On the iPhone, the first time: Settings → General → VPN & Device Management
   → trust your developer certificate.

With a free Apple ID the app stops opening after 7 days; run it from Xcode
again to renew it.

## Use

1. Open **Link Motion** on the iPhone once. With "Keep running in background"
   on (the default) and location allowed, it keeps serving after you leave it;
   the status bar shows the location indicator. Location is read at the
   coarsest accuracy and never sent. Without it, iOS pauses the app as soon as
   it leaves the screen. (iOS 26's `BGContinuedProcessingTask` is meant for
   finite jobs with a progress bar and can be ended at any time, so it does not
   fit a continuous sensor stream.)
2. On the PC, iPhone Link → Settings → Developer → 3D phone → **iPhone motion**.
3. Over USB nothing else is needed. Over Wi-Fi or Tailscale, iPhone Link uses
   the address the Wi-Fi connection last used (or the one typed under
   Connect → Wi-Fi). Allow the Local Network prompt on the iPhone.

## Protocol

TCP port 47800. One JSON object per line:

```json
{"v":1,"t":12.5,"att":[0.01,-0.4,1.2],"q":[0,0,0,1],"g":[0,-0.9,-0.4],"rr":[0,0,0],"ua":[0,0,0],"kpa":101.2,"alt":0.4,"hdg":182.5,"bat":0.8}
```

Angles are radians, `kpa` kilopascals, `alt` metres since the app started,
`hdg` degrees from north. Fields the phone cannot measure are left out.

## Use the Mac's Simulator on the iPhone

This is part of **iPhone Link for Mac** (there is no separate app). It streams
a Simulator window to the **Simulator** tab of Link Motion as JPEG frames, and
your touches and buttons on the phone are played back on the Simulator.

1. On the Mac, open iPhone Link, then the side panel's **Simulator** tab, and
   turn on **Share the Simulator with the iPhone**. Build the app with
   `DEVELOPMENT_TEAM=<your team> ./build.sh` so macOS keeps the permissions
   between builds (a plain `./build.sh` signs ad hoc and asks again).
2. Open a Simulator (Xcode → Open Developer Tool → Simulator, or
   `xcrun simctl boot "iPhone 17 Pro" && open -a Simulator`).
3. Allow iPhone Link under System Settings → Privacy & Security → **Screen
   Recording** (to see the window) and **Accessibility** (to touch it). The tab
   has a button for each.
4. On the iPhone, open Link Motion → **Simulator**. Your Mac shows up when both
   are on the same Wi-Fi (Bonjour `_iplsim._tcp`). Otherwise type its address
   (a Tailscale name works too); the port is 47801.

What works: tap, drag and scroll by dragging (one finger), Home, App Switcher,
Lock, Rotate, Screenshot, Shake, and typing (with the Simulator's hardware
keyboard connected, the default). A touch moves the Mac's pointer for a moment
and puts it back, and brings Simulator to the front. Pinch and other
multi-finger gestures are not sent: the Simulator only takes them with the
Option key held, which is not done yet.

Protocol (`Shared/SimProtocol.swift`): each message is a 1-byte type, a 4-byte
big-endian length and the payload. The Mac sends `hello` (video size) and
`jpeg` frames (each one independent, so a late frame is simply skipped); the
phone sends touches (`down` / `move` / `up` with x and y from 0 to 1 across the
video), buttons, text and a request to send the picture again.

The stream is JPEG, not H.264, because it was faster on the Mac this was built
on: its H.264 encoder managed about 16 fps with a second of lag, JPEG takes
2 to 3 ms a frame. The frame rate then follows what ScreenCaptureKit delivers
for the Simulator window (about 16 fps on that Mac, whose Simulator renders in
software). The Mac app prints `[sim] captured N/s, sent N/s, JPEG X ms/frame` once a
second while streaming.
