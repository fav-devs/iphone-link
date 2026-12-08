//! Motion and sensor data from the iPhone Link Motion companion app.
//!
//! Apple sends no sensor data to a computer, so a small iOS app (source in
//! `ios-companion/`) reads CoreMotion (attitude, gravity, rotation rate), the
//! barometer and the compass and serves them as newline-delimited JSON on TCP
//! port [`MOTION_PORT`]. This module connects to it, over USB through usbmuxd
//! when the iPhone is plugged in, else over Wi-Fi to its last known address,
//! and keeps the latest sample.
//!
//! One sample per line, for example:
//! `{"v":1,"t":12.5,"att":[roll,pitch,yaw],"q":[x,y,z,w],"g":[x,y,z],"rr":[x,y,z],"ua":[x,y,z],"kpa":101.2,"alt":0.4,"hdg":182.5,"bat":0.8}`
//! Angles are radians, `kpa` is air pressure, `alt` metres relative to the
//! start, `hdg` degrees from magnetic north. Fields the phone cannot provide
//! are left out.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use idevice::provider::IdeviceProvider as _;
use idevice::usbmuxd::{Connection, UsbmuxdAddr};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};

/// TCP port the companion app listens on.
pub const MOTION_PORT: u16 = 47_800;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MotionSample {
    /// Roll, pitch, yaw in radians (CoreMotion attitude).
    pub attitude: Option<[f64; 3]>,
    pub quaternion: Option<[f64; 4]>,
    pub gravity: Option<[f64; 3]>,
    pub rotation_rate: Option<[f64; 3]>,
    pub user_accel: Option<[f64; 3]>,
    pub pressure_kpa: Option<f64>,
    pub relative_altitude_m: Option<f64>,
    pub heading_deg: Option<f64>,
    pub battery: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct MotionStatus {
    pub enabled: bool,
    pub connected: bool,
    /// "USB" or "Wi-Fi" while connected.
    pub via: String,
    pub last_error: Option<String>,
    pub samples: u64,
    pub age_ms: Option<u64>,
}

struct State {
    latest: Option<(MotionSample, Instant)>,
    connected_via: Option<String>,
    last_error: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    latest: None,
    connected_via: None,
    last_error: None,
});
static ENABLED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static SAMPLES: AtomicU64 = AtomicU64::new(0);

fn arr<const N: usize>(v: &Value, key: &str) -> Option<[f64; N]> {
    let a = v.get(key)?.as_array()?;
    if a.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64()?;
    }
    Some(out)
}

/// Parses one line of the companion protocol.
pub fn parse_line(line: &str) -> Option<MotionSample> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if !v.is_object() {
        return None;
    }
    let num = |k: &str| v.get(k).and_then(Value::as_f64);
    Some(MotionSample {
        attitude: arr(&v, "att"),
        quaternion: arr(&v, "q"),
        gravity: arr(&v, "g"),
        rotation_rate: arr(&v, "rr"),
        user_accel: arr(&v, "ua"),
        pressure_kpa: num("kpa"),
        relative_altitude_m: num("alt"),
        heading_deg: num("hdg"),
        battery: num("bat"),
    })
}

/// The latest sample if it is fresher than `max_age`.
pub fn latest(max_age: Duration) -> Option<MotionSample> {
    let g = STATE.lock().ok()?;
    let (s, at) = g.latest.as_ref()?;
    (at.elapsed() <= max_age).then(|| s.clone())
}

pub fn status() -> MotionStatus {
    let g = STATE.lock();
    let (via, err, age) = match g {
        Ok(ref g) => (
            g.connected_via.clone(),
            g.last_error.clone(),
            g.latest.as_ref().map(|(_, at)| at.elapsed().as_millis() as u64),
        ),
        Err(_) => (None, None, None),
    };
    MotionStatus {
        enabled: ENABLED.load(Ordering::SeqCst),
        connected: via.is_some(),
        via: via.unwrap_or_default(),
        last_error: err,
        samples: SAMPLES.load(Ordering::Relaxed),
        age_ms: age,
    }
}

fn set_conn(via: Option<&str>, err: Option<String>) {
    if let Ok(mut g) = STATE.lock() {
        g.connected_via = via.map(str::to_string);
        if err.is_some() || via.is_some() {
            g.last_error = err;
        }
    }
}

/// Starts or stops listening to the companion app. Reconnects every few
/// seconds while enabled.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
    if !on || RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("motion-companion".into())
        .spawn(|| {
            while ENABLED.load(Ordering::SeqCst) {
                let res = crate::link::block_on(connect_and_read());
                set_conn(None, res.err());
                for _ in 0..20 {
                    if !ENABLED.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            set_conn(None, None);
            RUNNING.store(false, Ordering::SeqCst);
        });
}

async fn read_lines<R: tokio::io::AsyncRead + Unpin>(reader: R, via: &str) -> Result<(), String> {
    let mut lines = BufReader::new(reader).lines();
    // The TCP connection can succeed while the iPhone app is suspended (iOS
    // accepts it in the kernel but the app sends nothing), so only call the
    // companion connected once a sample has arrived.
    let mut announced = false;
    while ENABLED.load(Ordering::SeqCst) {
        let line = match tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await {
            Err(_) => return Err("The Motion app stopped sending: open Link Motion on the iPhone and turn on Keep running in background.".into()),
            Ok(Err(e)) => return Err(format!("read: {e}")),
            Ok(Ok(None)) => return Err("The Motion app closed the connection.".into()),
            Ok(Ok(Some(l))) => l,
        };
        if let Some(s) = parse_line(&line) {
            if !announced {
                announced = true;
                set_conn(Some(via), None);
                crate::diag_log::record("motion", &format!("companion connected via {via}"));
            }
            SAMPLES.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut g) = STATE.lock() {
                g.latest = Some((s, Instant::now()));
            }
        }
    }
    Ok(())
}

async fn connect_and_read() -> Result<(), String> {
    // USB first: usbmuxd forwards to the app's port with no network setup.
    if let Ok(mut mux) = crate::link::usbmux().await {
        if let Ok(devs) = mux.get_devices().await {
            if let Some(dev) = devs
                .into_iter()
                .find(|d| d.connection_type == Connection::Usb && !d.udid.is_empty())
            {
                if let Ok(addr) = UsbmuxdAddr::from_env_var() {
                    let provider = dev.to_provider(addr, "iphone-link-motion");
                    match tokio::time::timeout(Duration::from_secs(3), provider.connect(MOTION_PORT)).await {
                        Ok(Ok(idev)) => {
                            let sock = idev
                                .get_socket()
                                .ok_or_else(|| "usbmux socket missing".to_string())?;
                            return read_lines(sock, "USB").await;
                        }
                        Ok(Err(e)) => {
                            set_conn(None, Some(format!("USB: Motion app not reachable ({e}). Open it on the iPhone.")));
                        }
                        Err(_) => set_conn(None, Some("USB: connect timed out".into())),
                    }
                }
            }
        }
    }
    // Wi-Fi: the last address the Wi-Fi pairing saw (or a typed one).
    let ips: Vec<String> = crate::wifi::all_records()
        .iter()
        .filter_map(|r| {
            crate::wifi::get_device_wifi_state(&r.udid)
                .get("last_ip")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .filter(|ip| !ip.is_empty())
        .collect();
    for ip in ips {
        let Ok(ipaddr) = ip.parse::<std::net::IpAddr>() else { continue };
        let addr = std::net::SocketAddr::new(ipaddr, MOTION_PORT);
        if let Ok(Ok(sock)) =
            tokio::time::timeout(Duration::from_secs(2), tokio::net::TcpStream::connect(addr)).await
        {
            let _ = sock.set_nodelay(true);
            return read_lines(sock, "Wi-Fi").await;
        }
    }
    Err("Motion app not found. Open the Link Motion app on the iPhone (USB, or the same Wi-Fi).".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_line() {
        let s = parse_line(r#"{"v":1,"t":1.5,"att":[0.1,-0.2,3.0],"q":[0,0,0,1],"g":[0,-1,0],"kpa":101.325,"alt":-0.5,"hdg":90}"#).unwrap();
        assert_eq!(s.attitude, Some([0.1, -0.2, 3.0]));
        assert_eq!(s.quaternion, Some([0.0, 0.0, 0.0, 1.0]));
        assert_eq!(s.pressure_kpa, Some(101.325));
        assert_eq!(s.relative_altitude_m, Some(-0.5));
        assert_eq!(s.heading_deg, Some(90.0));
        assert_eq!(s.rotation_rate, None);
    }

    #[test]
    fn rejects_garbage_and_wrong_shapes() {
        assert!(parse_line("not json").is_none());
        assert!(parse_line("[1,2]").is_none());
        let s = parse_line(r#"{"att":[1,2]}"#).unwrap();
        assert_eq!(s.attitude, None);
    }
}
