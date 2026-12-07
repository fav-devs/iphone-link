import CoreLocation
import CoreMotion
import Foundation
import Network
import UIKit

/// Serves the phone's motion sensors to iPhone Link on the PC.
///
/// Listens on TCP port 47800. The PC connects over USB (usbmuxd forwards the
/// port, no network needed) or over Wi-Fi / Tailscale to the phone's address.
/// Every connected client gets one JSON object per line, about 30 a second:
///
///     {"v":1,"t":12.5,"att":[roll,pitch,yaw],"q":[x,y,z,w],"g":[x,y,z],
///      "rr":[x,y,z],"ua":[x,y,z],"kpa":101.2,"alt":0.4,"hdg":182.5,"bat":0.8}
///
/// Angles are radians, `kpa` is air pressure in kilopascals, `alt` metres
/// relative to when the app started, `hdg` degrees from north.
/// Everything runs on the main queue, so callbacks assume main-actor isolation.
@MainActor
final class MotionServer: NSObject, ObservableObject, CLLocationManagerDelegate {
    static let port: UInt16 = 47_800

    @Published private(set) var running = false
    @Published private(set) var clients = 0
    @Published private(set) var status = "Stopped"
    @Published private(set) var roll = 0.0
    @Published private(set) var pitch = 0.0
    @Published private(set) var yaw = 0.0
    @Published private(set) var pressureKPa: Double?
    @Published private(set) var relativeAltitude: Double?
    @Published private(set) var heading: Double?
    @Published private(set) var addresses: [String] = []
    @Published private(set) var samplesSent = 0
    /// The user wants the server on (it is restarted when the app returns).
    private(set) var wanted = false
    /// Keep running after the user leaves the app (background location session).
    @Published private(set) var keepAlive = UserDefaults.standard.object(forKey: "keepAlive") as? Bool ?? true
    @Published private(set) var backgroundNote = ""
    private var backgroundSession: CLBackgroundActivitySession?

    private let motion = CMMotionManager()
    private let altimeter = CMAltimeter()
    private let location = CLLocationManager()
    private var listener: NWListener?
    private var connections: [ObjectIdentifier: NWConnection] = [:]

    // MARK: Start and stop

    func start() {
        wanted = true
        if listener == nil { startListener() }
        if !running {
            startSensors()
            running = true
        }
        UIApplication.shared.isIdleTimerDisabled = true
        addresses = Self.localAddresses()
        updateKeepAlive()
    }

    func setKeepAlive(_ on: Bool) {
        keepAlive = on
        UserDefaults.standard.set(on, forKey: "keepAlive")
        updateKeepAlive()
    }

    /// iOS suspends apps soon after they leave the screen. A background
    /// location session is the supported way for an app to keep running: the
    /// status bar shows the location indicator, and motion updates and the
    /// listener keep working. Location itself is read at the coarsest accuracy
    /// and never sent anywhere.
    private func updateKeepAlive() {
        guard keepAlive, running else {
            backgroundSession?.invalidate()
            backgroundSession = nil
            location.allowsBackgroundLocationUpdates = false
            location.stopUpdatingLocation()
            backgroundNote = keepAlive ? "" : "Only runs while this app is on screen."
            return
        }
        location.delegate = self
        switch location.authorizationStatus {
        case .notDetermined:
            location.requestWhenInUseAuthorization()
            backgroundNote = "Allow location so the app can keep running in the background."
            return
        case .denied, .restricted:
            backgroundNote = "Location is off for this app, so it stops in the background. Settings > Privacy > Location Services > Link Motion."
            return
        default:
            break
        }
        if backgroundSession == nil { backgroundSession = CLBackgroundActivitySession() }
        location.desiredAccuracy = kCLLocationAccuracyThreeKilometers
        location.distanceFilter = CLLocationDistanceMax
        location.pausesLocationUpdatesAutomatically = false
        location.allowsBackgroundLocationUpdates = true
        location.showsBackgroundLocationIndicator = true
        location.startUpdatingLocation()
        backgroundNote = "Keeps running in the background (location indicator shows)."
    }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        MainActor.assumeIsolated { self.updateKeepAlive() }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {}

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {}

    func stop() {
        wanted = false
        stopListener()
        motion.stopDeviceMotionUpdates()
        altimeter.stopRelativeAltitudeUpdates()
        location.stopUpdatingHeading()
        running = false
        updateKeepAlive()
        status = "Stopped"
        UIApplication.shared.isIdleTimerDisabled = false
    }

    private func startListener() {
        do {
            let params = NWParameters.tcp
            params.allowLocalEndpointReuse = true
            guard let port = NWEndpoint.Port(rawValue: Self.port) else { return }
            let l = try NWListener(using: params, on: port)
            l.newConnectionHandler = { [weak self] conn in
                MainActor.assumeIsolated { self?.accept(conn) }
            }
            l.stateUpdateHandler = { [weak self] state in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    switch state {
                    case .ready:
                        self.status = self.clients > 0 ? "Connected to the PC" : "Waiting for the PC"
                    case .failed(let error):
                        self.status = "Listener failed: \(error.localizedDescription)"
                        self.stopListener()
                    default:
                        break
                    }
                }
            }
            l.start(queue: .main)
            listener = l
        } catch {
            status = "Could not listen on port \(Self.port): \(error.localizedDescription)"
        }
    }

    private func stopListener() {
        listener?.cancel()
        listener = nil
        for c in connections.values { c.cancel() }
        connections.removeAll()
        clients = 0
    }

    // MARK: Clients

    private func accept(_ conn: NWConnection) {
        let id = ObjectIdentifier(conn)
        conn.stateUpdateHandler = { [weak self] state in
            switch state {
            case .failed, .cancelled: MainActor.assumeIsolated { self?.drop(id) }
            default: break
            }
        }
        connections[id] = conn
        clients = connections.count
        status = "Connected to the PC"
        conn.start(queue: .main)
        watchForClose(conn, id: id)
    }

    /// The PC never sends anything; a read only completes when it disconnects.
    private func watchForClose(_ conn: NWConnection, id: ObjectIdentifier) {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 1024) { [weak self] _, _, done, error in
            let closed = done || error != nil
            MainActor.assumeIsolated {
                if closed {
                    conn.cancel()
                    self?.drop(id)
                } else {
                    self?.watchForClose(conn, id: id)
                }
            }
        }
    }

    private func drop(_ id: ObjectIdentifier) {
        guard connections.removeValue(forKey: id) != nil else { return }
        clients = connections.count
        if clients == 0, listener != nil { status = "Waiting for the PC" }
    }

    // MARK: Sensors

    private func startSensors() {
        if motion.isDeviceMotionAvailable {
            motion.deviceMotionUpdateInterval = 1.0 / 30.0
            motion.startDeviceMotionUpdates(using: .xArbitraryZVertical, to: .main) { [weak self] dm, _ in
                guard let dm else { return }
                MainActor.assumeIsolated { self?.publish(dm) }
            }
        } else {
            status = "This device has no motion sensors"
        }
        if CMAltimeter.isRelativeAltitudeAvailable() {
            altimeter.startRelativeAltitudeUpdates(to: .main) { [weak self] data, _ in
                guard let data else { return }
                let kpa = data.pressure.doubleValue
                let alt = data.relativeAltitude.doubleValue
                MainActor.assumeIsolated {
                    self?.pressureKPa = kpa
                    self?.relativeAltitude = alt
                }
            }
        }
        if CLLocationManager.headingAvailable() {
            // Heading updates need no location permission.
            location.delegate = self
            location.headingFilter = 1
            location.startUpdatingHeading()
        }
        UIDevice.current.isBatteryMonitoringEnabled = true
    }

    // The location manager was created on the main thread, so it calls back there.
    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateHeading newHeading: CLHeading) {
        let h = newHeading.trueHeading >= 0 ? newHeading.trueHeading : newHeading.magneticHeading
        MainActor.assumeIsolated { self.heading = h }
    }

    private func publish(_ dm: CMDeviceMotion) {
        let a = dm.attitude
        roll = a.roll
        pitch = a.pitch
        yaw = a.yaw
        guard !connections.isEmpty else { return }

        var o: [String: Any] = [
            "v": 1,
            "t": dm.timestamp,
            "att": [a.roll, a.pitch, a.yaw],
            "q": [a.quaternion.x, a.quaternion.y, a.quaternion.z, a.quaternion.w],
            "g": [dm.gravity.x, dm.gravity.y, dm.gravity.z],
            "rr": [dm.rotationRate.x, dm.rotationRate.y, dm.rotationRate.z],
            "ua": [dm.userAcceleration.x, dm.userAcceleration.y, dm.userAcceleration.z],
        ]
        if let p = pressureKPa { o["kpa"] = p }
        if let r = relativeAltitude { o["alt"] = r }
        if let h = heading { o["hdg"] = h }
        let battery = UIDevice.current.batteryLevel
        if battery >= 0 { o["bat"] = Double(battery) }

        guard var line = try? JSONSerialization.data(withJSONObject: o) else { return }
        line.append(0x0A)
        for c in connections.values {
            c.send(content: line, completion: .contentProcessed { _ in })
        }
        samplesSent += 1
    }

    // MARK: Addresses

    /// IPv4 addresses the PC can use over Wi-Fi or Tailscale (100.x).
    nonisolated static func localAddresses() -> [String] {
        var out: [String] = []
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddr) == 0, let first = ifaddr else { return out }
        defer { freeifaddrs(ifaddr) }
        for ptr in sequence(first: first, next: { $0.pointee.ifa_next }) {
            let ifa = ptr.pointee
            guard let sa = ifa.ifa_addr, sa.pointee.sa_family == UInt8(AF_INET) else { continue }
            let name = String(cString: ifa.ifa_name)
            guard name.hasPrefix("en") || name.hasPrefix("utun") else { continue }
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            if getnameinfo(sa, socklen_t(sa.pointee.sa_len), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST) == 0 {
                let ip = String(cString: host)
                let label = name.hasPrefix("utun") ? "VPN / Tailscale" : "Wi-Fi"
                out.append("\(ip)  (\(label))")
            }
        }
        return out
    }
}
