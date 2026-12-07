//! Developer tools over the live mirroring tunnel (USB or Wi-Fi, iOS 17+ with
//! the Developer Disk Image mounted): the same CoreDevice services Xcode and
//! `devicectl` use. Apps, processes, screenshots, orientation, simulated
//! location, the clipboard and the system log.
//!
//! Every call opens its own connection to the service over the session's
//! tunnel, so it works while mirroring runs. Without a live session each call
//! returns an error saying so.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use idevice::core_device::{
    AppServiceClient, OrientationServiceClient, PasteboardServiceClient, ScreenCaptureServiceClient,
};
use idevice::RsdService as _;

const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// An installed app.
#[derive(Debug, Clone)]
pub struct AppInfo {
    pub bundle_id: String,
    pub name: String,
    pub version: Option<String>,
    pub first_party: bool,
    pub developer_app: bool,
}

/// A running process.
#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub path: String,
}

/// Runs `f` against a fresh connection to the live session, with a timeout.
fn with_session<T, F, Fut>(what: &str, f: F) -> Result<T, String>
where
    F: FnOnce(crate::physical_stream::LiveRsdProvider, idevice::rsd::RsdHandshake) -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let (provider, rsd) = crate::physical_stream::live_rsd()
        .ok_or_else(|| "No live mirroring session. Start USB or Wi-Fi mirroring first.".to_string())?;
    crate::link::block_on(async move {
        match tokio::time::timeout(CALL_TIMEOUT, f(provider, rsd)).await {
            Ok(r) => r,
            Err(_) => Err(format!("{what} timed out")),
        }
    })
}

fn err(what: &'static str) -> impl Fn(idevice::IdeviceError) -> String {
    move |e| format!("{what}: {e}")
}

/// Whether a live session is available for the tools.
pub fn is_available() -> bool {
    crate::physical_stream::live_rsd().is_some()
}

/// A PNG screenshot straight from the iPhone, at its native resolution.
pub fn screenshot_png() -> Result<Vec<u8>, String> {
    with_session("screenshot", |mut p, mut rsd| async move {
        let mut c = ScreenCaptureServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("screen capture service"))?;
        c.take_screenshot(None, idevice::core_device::ImageFormat::Png)
            .await
            .map_err(err("screenshot"))
    })
}

/// Installed apps. `include_system` adds Apple's built-in apps.
pub fn list_apps(include_system: bool) -> Result<Vec<AppInfo>, String> {
    with_session("list apps", |mut p, mut rsd| async move {
        let mut c = AppServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("app service"))?;
        let apps = c
            .list_apps(false, true, false, false, include_system)
            .await
            .map_err(err("list apps"))?;
        let mut out: Vec<AppInfo> = apps
            .into_iter()
            .filter(|a| !a.is_hidden)
            .map(|a| AppInfo {
                bundle_id: a.bundle_identifier,
                name: a.name,
                version: a.version,
                first_party: a.is_first_party,
                developer_app: a.is_developer_app,
            })
            .collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    })
}

/// Launches (or brings to the front) the app with `bundle_id`. Returns its pid.
pub fn launch_app(bundle_id: &str, relaunch: bool) -> Result<u32, String> {
    let bundle_id = bundle_id.to_string();
    with_session("launch app", |mut p, mut rsd| async move {
        let mut c = AppServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("app service"))?;
        let res = c
            .launch_application(bundle_id, &[], relaunch, false, None, None, None)
            .await
            .map_err(err("launch"))?;
        Ok(res.pid)
    })
}

/// Running processes.
pub fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    with_session("list processes", |mut p, mut rsd| async move {
        let mut c = AppServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("app service"))?;
        let procs = c.list_processes().await.map_err(err("list processes"))?;
        Ok(procs
            .into_iter()
            .map(|t| ProcessInfo {
                pid: t.pid,
                path: t
                    .executable_url
                    .map(|u| u.relative.trim_start_matches("file://").to_string())
                    .unwrap_or_default(),
            })
            .collect())
    })
}

/// Ends a process (SIGKILL).
pub fn kill_process(pid: u32) -> Result<(), String> {
    with_session("kill process", |mut p, mut rsd| async move {
        let mut c = AppServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("app service"))?;
        c.send_signal(pid, 9).await.map_err(err("kill"))?;
        Ok(())
    })
}

/// Rotates the iPhone 90 degrees (`left` = counter-clockwise, `right` =
/// clockwise). Returns the resulting orientation and whether rotation lock is on.
pub fn rotate(direction: &str) -> Result<(String, bool), String> {
    use idevice::core_device::RotationDirection;
    let dir = match direction.trim().to_ascii_lowercase().as_str() {
        "left" | "ccw" | "counterclockwise" => RotationDirection::Left,
        "right" | "cw" | "clockwise" => RotationDirection::Right,
        other => return Err(format!("unknown direction `{other}` (use left or right)")),
    };
    with_session("rotate", |mut p, mut rsd| async move {
        let mut c = OrientationServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("device control service"))?;
        let st = c.rotate(dir).await.map_err(err("rotate"))?;
        Ok((format!("{:?}", st.orientation), st.locked))
    })
}

/// Text on the iPhone's general clipboard, if any.
pub fn clipboard_get_text() -> Result<Option<String>, String> {
    with_session("read clipboard", |mut p, mut rsd| async move {
        let mut c = PasteboardServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("pasteboard service"))?;
        let snap = c
            .get(idevice::core_device::GENERAL_PASTEBOARD)
            .await
            .map_err(err("read clipboard"))?;
        Ok(snap.text())
    })
}

/// Puts `text` on the iPhone's general clipboard.
pub fn clipboard_set_text(text: &str) -> Result<(), String> {
    let text = text.to_string();
    with_session("set clipboard", |mut p, mut rsd| async move {
        let mut c = PasteboardServiceClient::connect_rsd(&mut p, &mut rsd)
            .await
            .map_err(err("pasteboard service"))?;
        c.set_text(&text, idevice::core_device::GENERAL_PASTEBOARD)
            .await
            .map_err(err("set clipboard"))
    })
}

// ---------------------------------------------------------------------------
// Simulated location (DVT LocationSimulation). The simulation lasts while its
// connection stays open, so a task holds it until cleared or the session ends.
// ---------------------------------------------------------------------------

enum LocationCmd {
    Set(f64, f64, std::sync::mpsc::Sender<Result<(), String>>),
    Clear(std::sync::mpsc::Sender<Result<(), String>>),
}

fn location_slot() -> &'static Mutex<Option<tokio::sync::mpsc::UnboundedSender<LocationCmd>>> {
    static SLOT: OnceLock<Mutex<Option<tokio::sync::mpsc::UnboundedSender<LocationCmd>>>> =
        OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn send_location_cmd(make: impl Fn(std::sync::mpsc::Sender<Result<(), String>>) -> LocationCmd) -> Result<(), String> {
    for _ in 0..2 {
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        let sent = location_slot()
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|tx| tx.send(make(reply_tx.clone())).is_ok()))
            .unwrap_or(false);
        if sent {
            return reply_rx
                .recv_timeout(CALL_TIMEOUT)
                .unwrap_or_else(|_| Err("location simulation did not answer".into()));
        }
        start_location_task()?;
    }
    Err("location simulation is not available".into())
}

fn start_location_task() -> Result<(), String> {
    let (mut provider, mut rsd) = crate::physical_stream::live_rsd()
        .ok_or_else(|| "No live mirroring session. Start USB or Wi-Fi mirroring first.".to_string())?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<LocationCmd>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    // A plain thread rather than a runtime task: the DVT client's future is not
    // `Send` as far as the compiler can prove.
    let _ = std::thread::Builder::new().name("devtools-location".into()).spawn(move || crate::link::block_on(async move {
        use idevice::dvt::location_simulation::LocationSimulationClient;
        use idevice::dvt::remote_server::RemoteServerClient;
        let client = tokio::time::timeout(
            CALL_TIMEOUT,
            RemoteServerClient::connect_rsd(&mut provider, &mut rsd),
        )
        .await;
        let mut client = match client {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                let _ = ready_tx.send(Err(format!("instruments service: {e}")));
                return;
            }
            Err(_) => {
                let _ = ready_tx.send(Err("instruments service timed out".into()));
                return;
            }
        };
        let mut sim = match LocationSimulationClient::new(&mut client).await {
            Ok(s) => s,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("location simulation: {e}")));
                return;
            }
        };
        let _ = ready_tx.send(Ok(()));
        while let Some(cmd) = rx.recv().await {
            match cmd {
                LocationCmd::Set(lat, lon, reply) => {
                    let r = sim.set(lat, lon).await.map_err(|e| format!("set location: {e}"));
                    let failed = r.is_err();
                    let _ = reply.send(r);
                    if failed {
                        break;
                    }
                }
                LocationCmd::Clear(reply) => {
                    let _ = reply.send(sim.clear().await.map_err(|e| format!("clear location: {e}")));
                    break;
                }
            }
        }
    }));
    match ready_rx.recv_timeout(CALL_TIMEOUT + Duration::from_secs(2)) {
        Ok(Ok(())) => {
            if let Ok(mut g) = location_slot().lock() {
                *g = Some(tx);
            }
            Ok(())
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err("location simulation timed out".into()),
    }
}

/// Simulates the iPhone's GPS location until cleared or mirroring stops.
pub fn set_location(latitude: f64, longitude: f64) -> Result<(), String> {
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return Err("latitude must be -90..90 and longitude -180..180".into());
    }
    send_location_cmd(|r| LocationCmd::Set(latitude, longitude, r))
}

/// Stops simulating the location.
pub fn clear_location() -> Result<(), String> {
    let has_task = location_slot().lock().map(|g| g.is_some()).unwrap_or(false);
    if !has_task {
        return Ok(());
    }
    let r = send_location_cmd(LocationCmd::Clear);
    if let Ok(mut g) = location_slot().lock() {
        *g = None;
    }
    r
}

// ---------------------------------------------------------------------------
// System log (syslog_relay over the tunnel). Lines go into a ring buffer with
// sequence numbers so callers can poll for new lines.
// ---------------------------------------------------------------------------

const LOG_CAPACITY: usize = 5000;

struct LogBuffer {
    lines: VecDeque<(u64, String)>,
}

fn log_buffer() -> &'static Mutex<LogBuffer> {
    static BUF: OnceLock<Mutex<LogBuffer>> = OnceLock::new();
    BUF.get_or_init(|| {
        Mutex::new(LogBuffer {
            lines: VecDeque::with_capacity(LOG_CAPACITY),
        })
    })
}

static LOG_SEQ: AtomicU64 = AtomicU64::new(0);
static LOG_RUNNING: AtomicBool = AtomicBool::new(false);
static LOG_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// Starts reading the iPhone's system log into the buffer, if not already.
pub fn start_log_capture() -> Result<(), String> {
    if LOG_RUNNING.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let Some((mut provider, mut rsd)) = crate::physical_stream::live_rsd() else {
        LOG_RUNNING.store(false, Ordering::Release);
        return Err("No live mirroring session. Start USB or Wi-Fi mirroring first.".into());
    };
    crate::link::runtime().spawn(async move {
        let res: Result<(), String> = async {
            let mut c = tokio::time::timeout(
                CALL_TIMEOUT,
                idevice::syslog_relay::SyslogRelayClient::connect_rsd(&mut provider, &mut rsd),
            )
            .await
            .map_err(|_| "system log service timed out".to_string())?
            .map_err(|e| format!("system log service: {e}"))?;
            if let Ok(mut g) = LOG_ERROR.lock() {
                *g = None;
            }
            loop {
                let line = c.next().await.map_err(|e| format!("system log: {e}"))?;
                let line = line.trim_end_matches(['\n', '\0']).to_string();
                if line.is_empty() {
                    continue;
                }
                let seq = LOG_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
                if let Ok(mut b) = log_buffer().lock() {
                    if b.lines.len() >= LOG_CAPACITY {
                        b.lines.pop_front();
                    }
                    b.lines.push_back((seq, line));
                }
            }
        }
        .await;
        if let Err(e) = res {
            crate::diag_log::record("devtools", &format!("log capture ended: {e}"));
            if let Ok(mut g) = LOG_ERROR.lock() {
                *g = Some(e);
            }
        }
        LOG_RUNNING.store(false, Ordering::Release);
    });
    Ok(())
}

/// Whether the system log is being captured, and the last capture error.
pub fn log_capture_state() -> (bool, Option<String>) {
    (
        LOG_RUNNING.load(Ordering::Acquire),
        LOG_ERROR.lock().ok().and_then(|g| g.clone()),
    )
}

/// Log lines with sequence numbers above `since`, newest last, at most `max`,
/// keeping only lines that contain `filter` (case-insensitive) when given.
/// Returns the lines and the latest sequence number.
pub fn logs_since(since: u64, filter: Option<&str>, max: usize) -> (Vec<(u64, String)>, u64) {
    let needle = filter.map(|f| f.to_lowercase()).filter(|f| !f.is_empty());
    let latest = LOG_SEQ.load(Ordering::Acquire);
    let Ok(b) = log_buffer().lock() else {
        return (Vec::new(), latest);
    };
    let mut out: Vec<(u64, String)> = b
        .lines
        .iter()
        .rev()
        .filter(|(seq, line)| {
            *seq > since && needle.as_ref().is_none_or(|n| line.to_lowercase().contains(n))
        })
        .take(max.max(1))
        .cloned()
        .collect();
    out.reverse();
    (out, latest)
}

/// Empties the log buffer.
pub fn clear_logs() {
    if let Ok(mut b) = log_buffer().lock() {
        b.lines.clear();
    }
}

/// Ends session-scoped state (location simulation, log capture flag). Called
/// when the mirroring session that owns the tunnel stops.
pub(crate) fn on_session_end() {
    if let Ok(mut g) = location_slot().lock() {
        *g = None;
    }
}
