//! Which iPhone to mirror and over which link, from what the supervisor sees
//! (USB devices, Wi-Fi pair records, a typed address). Pure Rust so the rules
//! are unit-tested on any host; `session.rs` does the I/O.

use std::net::IpAddr;

/// How the user wants to reach the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Cable,
    Wifi,
}

impl Transport {
    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Cable => "usb",
            Transport::Wifi => "wifi",
        }
    }

    /// Accepts the Windows UI's names too ("usb", "cable", "wifi").
    pub fn parse(s: &str) -> Transport {
        if s.trim().eq_ignore_ascii_case("wifi") || s.trim().eq_ignore_ascii_case("wi-fi") {
            Transport::Wifi
        } else {
            Transport::Cable
        }
    }
}

/// A phone that has a Wi-Fi pair record on this Mac.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WifiDevice {
    pub udid: String,
    /// Last known address (from discovery, usbmuxd or the saved state).
    pub ip: Option<String>,
    /// Found on the network by the last probe.
    pub online: bool,
}

/// What the supervisor should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    StartUsb { udid: String },
    /// `ip` may be empty: the worker then finds the phone with mDNS.
    StartWifi { udid: String, ip: String },
    /// No Wi-Fi pair record yet, but the phone is on the cable: pair first.
    SetupWifiOverUsb { udid: String },
    Wait { title: String, detail: String },
}

/// Checks a typed address. Returns the trimmed address, or a message for the
/// user. Host names are accepted here (resolved later by the caller).
pub fn normalize_manual_address(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.parse::<IpAddr>().is_ok() {
        return Ok(Some(t.to_string()));
    }
    let host_ok = t.len() <= 253
        && t.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    if host_ok {
        Ok(Some(t.to_string()))
    } else {
        Err(format!(
            "\"{t}\" is not an address. Type the iPhone's IP address, for example 192.168.1.20 or a Tailscale 100.x.y.z address."
        ))
    }
}

/// Decides how to start mirroring.
///
/// - `selected`: the device the user picked, if any.
/// - `manual_ip`: a checked, resolved address typed by the user (Wi-Fi only).
/// - `usb`: UDIDs that usbmuxd reports on USB.
/// - `wifi`: phones with a Wi-Fi pair record.
pub fn plan_start(
    transport: Transport,
    selected: Option<&str>,
    manual_ip: Option<&str>,
    usb: &[String],
    wifi: &[WifiDevice],
) -> Plan {
    let selected = selected.map(str::trim).filter(|s| !s.is_empty());
    let is_sel = |u: &str| selected.is_some_and(|s| s.eq_ignore_ascii_case(u));
    match transport {
        Transport::Cable => {
            let pick = usb.iter().find(|u| is_sel(u)).or_else(|| usb.first());
            match pick {
                Some(u) => Plan::StartUsb { udid: u.clone() },
                None => Plan::Wait {
                    title: "Plug in and unlock your iPhone".into(),
                    detail: if wifi.is_empty() {
                        "Connect it to this Mac with a USB cable.".into()
                    } else {
                        "Connect it with a USB cable, or choose Wi-Fi.".into()
                    },
                },
            }
        }
        Transport::Wifi => {
            let rec = wifi
                .iter()
                .find(|d| is_sel(&d.udid))
                .or_else(|| wifi.iter().find(|d| d.online))
                .or_else(|| wifi.first());
            let Some(rec) = rec else {
                // No pair record. Pair over the cable if the phone is plugged in.
                if let Some(u) = usb.iter().find(|u| is_sel(u)).or_else(|| usb.first()) {
                    return Plan::SetupWifiOverUsb { udid: u.clone() };
                }
                return Plan::Wait {
                    title: "Set up Wi-Fi once with the cable".into(),
                    detail: "Plug the iPhone into this Mac once and unlock it. iPhone Link then pairs it for Wi-Fi.".into(),
                };
            };
            if let Some(ip) = manual_ip.map(str::trim).filter(|s| !s.is_empty()) {
                return Plan::StartWifi {
                    udid: rec.udid.clone(),
                    ip: ip.to_string(),
                };
            }
            let ip = rec.ip.clone().unwrap_or_default();
            if rec.online || !ip.is_empty() {
                Plan::StartWifi {
                    udid: rec.udid.clone(),
                    ip,
                }
            } else {
                Plan::Wait {
                    title: "Looking for your iPhone on Wi-Fi...".into(),
                    detail: "Unlock it and keep it on the same network as this Mac, or type its address.".into(),
                }
            }
        }
    }
}

/// Seconds to wait before trying again after a session ended with an error.
pub fn retry_delay_secs(transport: Transport, consecutive_failures: u32) -> u64 {
    let base = match transport {
        Transport::Cable => 3,
        Transport::Wifi => 4,
    };
    (base * (1 + consecutive_failures.min(4) as u64)).min(20)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(udid: &str, ip: Option<&str>, online: bool) -> WifiDevice {
        WifiDevice {
            udid: udid.into(),
            ip: ip.map(Into::into),
            online,
        }
    }

    #[test]
    fn cable_picks_selected_then_first() {
        let usb = vec!["A".to_string(), "B".to_string()];
        assert_eq!(
            plan_start(Transport::Cable, Some("b"), None, &usb, &[]),
            Plan::StartUsb { udid: "B".into() }
        );
        assert_eq!(
            plan_start(Transport::Cable, Some("Z"), None, &usb, &[]),
            Plan::StartUsb { udid: "A".into() }
        );
        assert!(matches!(
            plan_start(Transport::Cable, None, None, &[], &[]),
            Plan::Wait { .. }
        ));
    }

    #[test]
    fn wifi_without_record_pairs_over_usb_or_waits() {
        let usb = vec!["A".to_string()];
        assert_eq!(
            plan_start(Transport::Wifi, None, None, &usb, &[]),
            Plan::SetupWifiOverUsb { udid: "A".into() }
        );
        assert!(matches!(
            plan_start(Transport::Wifi, None, None, &[], &[]),
            Plan::Wait { .. }
        ));
    }

    #[test]
    fn wifi_manual_ip_wins_and_uses_the_selected_record() {
        let recs = vec![w("A", Some("10.0.0.2"), true), w("B", None, false)];
        assert_eq!(
            plan_start(Transport::Wifi, Some("B"), Some("100.64.1.2"), &[], &recs),
            Plan::StartWifi {
                udid: "B".into(),
                ip: "100.64.1.2".into()
            }
        );
    }

    #[test]
    fn wifi_prefers_online_and_waits_when_nothing_is_known() {
        let recs = vec![w("A", None, false), w("B", Some("192.168.1.9"), true)];
        assert_eq!(
            plan_start(Transport::Wifi, None, None, &[], &recs),
            Plan::StartWifi {
                udid: "B".into(),
                ip: "192.168.1.9".into()
            }
        );
        let recs = vec![w("A", None, false)];
        assert!(matches!(
            plan_start(Transport::Wifi, None, None, &[], &recs),
            Plan::Wait { .. }
        ));
        // Online through mDNS but no address yet: the worker discovers it.
        let recs = vec![w("A", None, true)];
        assert_eq!(
            plan_start(Transport::Wifi, None, None, &[], &recs),
            Plan::StartWifi {
                udid: "A".into(),
                ip: String::new()
            }
        );
    }

    #[test]
    fn manual_address_checks() {
        assert_eq!(normalize_manual_address("  "), Ok(None));
        assert_eq!(
            normalize_manual_address(" 192.168.1.4 "),
            Ok(Some("192.168.1.4".into()))
        );
        assert_eq!(
            normalize_manual_address("fd7a:115c:a1e0::1"),
            Ok(Some("fd7a:115c:a1e0::1".into()))
        );
        assert_eq!(
            normalize_manual_address("my-iphone.tail1234.ts.net"),
            Ok(Some("my-iphone.tail1234.ts.net".into()))
        );
        assert!(normalize_manual_address("http://1.2.3.4/").is_err());
        assert!(normalize_manual_address("a b").is_err());
    }

    #[test]
    fn transport_names() {
        assert_eq!(Transport::parse("wifi"), Transport::Wifi);
        assert_eq!(Transport::parse("Wi-Fi"), Transport::Wifi);
        assert_eq!(Transport::parse("usb"), Transport::Cable);
        assert_eq!(Transport::parse("cable"), Transport::Cable);
        assert_eq!(Transport::Wifi.as_str(), "wifi");
    }

    #[test]
    fn retry_backs_off_and_caps() {
        assert_eq!(retry_delay_secs(Transport::Cable, 0), 3);
        assert!(retry_delay_secs(Transport::Wifi, 1) > retry_delay_secs(Transport::Wifi, 0));
        assert_eq!(retry_delay_secs(Transport::Wifi, 100), 20);
    }
}
