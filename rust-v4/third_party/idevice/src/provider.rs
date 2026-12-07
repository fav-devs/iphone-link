//! iOS Device Connection Providers
//!
//! Provides abstractions for establishing connections to iOS devices through different
//! transport mechanisms (TCP, USB, etc.).

use std::{future::Future, pin::Pin};

#[cfg(feature = "tcp")]
use std::net::IpAddr;
#[cfg(feature = "tcp")]
use std::net::{SocketAddr, SocketAddrV6};

#[cfg(feature = "tcp")]
use tokio::net::TcpStream;

use crate::{Idevice, IdeviceError, ReadWrite, pairing_file::PairingFile};

#[cfg(feature = "usbmuxd")]
use crate::usbmuxd::UsbmuxdAddr;

/// Trait for providers that can establish connections to iOS devices
///
/// This is an async trait that abstracts over different connection methods
/// (TCP, USB, etc.).
pub trait IdeviceProvider: Unpin + Send + Sync + std::fmt::Debug {
    /// Establishes a connection to the specified port on the device
    ///
    /// # Arguments
    /// * `port` - The port number to connect to
    ///
    /// # Returns
    /// A future that resolves to an `Idevice` connection handle
    fn connect(
        &self,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Idevice, IdeviceError>> + Send>>;

    /// Returns a label identifying this provider/connection
    fn label(&self) -> &str;

    /// Retrieves the pairing file needed for secure communication
    ///
    /// # Returns
    /// A future that resolves to the device's `PairingFile`
    fn get_pairing_file(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<PairingFile, IdeviceError>> + Send>>;
}

pub trait RsdProvider: Unpin + Send + Sync + std::fmt::Debug {
    fn connect_to_service_port(
        &mut self,
        port: u16,
    ) -> impl std::future::Future<Output = Result<Box<dyn ReadWrite>, IdeviceError>> + Send;
}

/// TCP-based device connection provider
#[cfg(feature = "tcp")]
#[derive(Debug)]
pub struct TcpProvider {
    /// IP address of the device
    pub addr: std::net::IpAddr,
    /// An optional scope ID may be provided for IPv6 addresses.
    pub scope_id: Option<u32>,
    /// Pairing file for secure communication
    pub pairing_file: PairingFile,
    /// Label identifying this connection
    pub label: String,
}

#[cfg(feature = "tcp")]
impl IdeviceProvider for TcpProvider {
    /// Connects to the device over TCP
    ///
    /// # Arguments
    /// * `port` - The TCP port to connect to
    ///
    /// # Returns
    /// An `Idevice` wrapped in a future
    fn connect(
        &self,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Idevice, IdeviceError>> + Send>> {
        let addr = self.addr;
        let label = self.label.clone();
        let scope_id = self.scope_id.unwrap_or(0);
        Box::pin(async move {
            let socket_addr = match addr {
                IpAddr::V4(_) => SocketAddr::new(addr, port),
                IpAddr::V6(ipv6) => SocketAddr::V6(SocketAddrV6::new(ipv6, port, 0, scope_id)),
            };
            let stream = TcpStream::connect(socket_addr).await?;
            Ok(Idevice::new(Box::new(stream), label))
        })
    }

    /// Returns the connection label
    fn label(&self) -> &str {
        &self.label
    }

    /// Returns the pairing file (cloned from the provider)
    fn get_pairing_file(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<PairingFile, IdeviceError>> + Send>> {
        let pairing_file = self.pairing_file.clone();
        Box::pin(async move { Ok(pairing_file) })
    }
}

/// USB-based device connection provider using usbmuxd
#[cfg(feature = "usbmuxd")]
#[derive(Debug, Clone)]
pub struct UsbmuxdProvider {
    /// USB connection address
    pub addr: UsbmuxdAddr,
    /// Connection tag/identifier
    pub tag: u32,
    /// Device UDID
    pub udid: String,
    /// Device ID
    pub device_id: u32,
    /// Connection label
    pub label: String,
}

#[cfg(feature = "usbmuxd")]
impl IdeviceProvider for UsbmuxdProvider {
    /// Connects to the device over USB via usbmuxd
    ///
    /// # Arguments
    /// * `port` - The port number to connect to on the device
    ///
    /// # Returns
    /// An `Idevice` wrapped in a future
    fn connect(
        &self,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Idevice, IdeviceError>> + Send>> {
        let addr = self.addr.clone();
        let tag = self.tag;
        let device_id = self.device_id;
        let label = self.label.clone();

        Box::pin(async move {
            let usbmuxd = addr.connect(tag).await?;
            usbmuxd.connect_to_device(device_id, port, &label).await
        })
    }

    /// Returns the connection label
    fn label(&self) -> &str {
        &self.label
    }

    /// Retrieves the pairing record from usbmuxd
    fn get_pairing_file(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<PairingFile, IdeviceError>> + Send>> {
        let addr = self.addr.clone();
        let tag = self.tag;
        let udid = self.udid.clone();
        let device_id = self.device_id;

        Box::pin(async move {
            // iphone-link: look in several places, then pair if allowed.
            let mut reasons = Vec::new();
            let from_mux = async {
                let mut usbmuxd = addr.connect(tag).await?;
                usbmuxd.get_pair_record(&udid).await
            }
            .await;
            match from_mux {
                Ok(pf) => return Ok(pf),
                Err(e) => reasons.push(format!("usbmuxd: {e}")),
            }
            for path in [app_pair_record_path(&udid), lockdown_pair_record_path(&udid)]
                .into_iter()
                .flatten()
            {
                match std::fs::read(&path) {
                    Ok(bytes) => match PairingFile::from_bytes(&bytes) {
                        Ok(pf) => return Ok(pf),
                        Err(e) => reasons.push(format!("{}: {e}", path.display())),
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => reasons.push(format!("{}: {e}", path.display())),
                }
            }
            if pair_record_dir().is_some() {
                let provider = UsbmuxdProvider {
                    addr: addr.clone(),
                    tag,
                    udid: udid.clone(),
                    device_id,
                    label: "iphone-link-pair".into(),
                };
                match pair_and_save(&provider, &addr, tag).await {
                    Ok(pf) => return Ok(pf),
                    Err(e) => reasons.push(format!("pairing: {e}")),
                }
            }
            Err(IdeviceError::UnexpectedResponse(format!(
                "no pair record for this iPhone ({})",
                reasons.join("; ")
            )))
        })
    }
}

#[cfg(feature = "tcp")]
impl RsdProvider for std::net::IpAddr {
    async fn connect_to_service_port(
        &mut self,
        port: u16,
    ) -> Result<Box<dyn ReadWrite>, IdeviceError> {
        Ok(Box::new(
            tokio::net::TcpStream::connect((*self, port)).await?,
        ))
    }
}

// iphone-link: path of a device's pair record in the system lockdown folder.
#[cfg(feature = "usbmuxd")]
fn lockdown_pair_record_path(udid: &str) -> Option<std::path::PathBuf> {
    let udid = udid.trim();
    if udid.is_empty() || udid.contains(['/', '\\', '.']) {
        return None;
    }
    #[cfg(windows)]
    let dir = std::env::var_os("ALLUSERSPROFILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\ProgramData"))
        .join("Apple")
        .join("Lockdown");
    #[cfg(target_os = "macos")]
    let dir = std::path::PathBuf::from("/var/db/lockdown");
    #[cfg(not(any(windows, target_os = "macos")))]
    let dir = std::path::PathBuf::from("/var/lib/lockdown");
    let path = dir.join(format!("{udid}.plist"));
    Some(path)
}

// iphone-link: app-owned pair records. When the app sets a directory, records
// it creates by pairing are stored there as `<udid>.plist`.
#[cfg(feature = "usbmuxd")]
static PAIR_RECORD_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Sets the directory for app-owned pair records and enables pairing with the
/// device (the user taps Trust) when no other record is available.
#[cfg(feature = "usbmuxd")]
pub fn set_pair_record_dir(dir: impl Into<std::path::PathBuf>) {
    let _ = PAIR_RECORD_DIR.set(dir.into());
}

#[cfg(feature = "usbmuxd")]
fn pair_record_dir() -> Option<&'static std::path::PathBuf> {
    PAIR_RECORD_DIR.get()
}

#[cfg(feature = "usbmuxd")]
fn app_pair_record_path(udid: &str) -> Option<std::path::PathBuf> {
    let udid = udid.trim();
    if udid.is_empty() || udid.contains(['/', '\\', '.']) {
        return None;
    }
    pair_record_dir().map(|d| d.join(format!("{udid}.plist")))
}

/// Pairs with the device over lockdown (the device shows "Trust This
/// Computer?") and saves the record in the app's pair record directory.
#[cfg(all(feature = "usbmuxd", feature = "pair"))]
async fn pair_and_save(
    provider: &UsbmuxdProvider,
    addr: &UsbmuxdAddr,
    tag: u32,
) -> Result<PairingFile, IdeviceError> {
    use crate::IdeviceService as _;
    let path = app_pair_record_path(&provider.udid)
        .ok_or_else(|| IdeviceError::UnexpectedResponse("no pair record directory".into()))?;
    let system_buid = match addr.connect(tag).await {
        Ok(mut mux) => mux.get_buid().await.ok(),
        Err(_) => None,
    }
    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string().to_uppercase());
    let host_id = uuid::Uuid::new_v4().to_string().to_uppercase();
    let host_name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "iPhone Link".into());
    let mut lockdown = crate::lockdown::LockdownClient::connect(provider).await?;
    let mut pf = lockdown.pair(host_id, system_buid, Some(&host_name)).await?;
    pf.udid = Some(provider.udid.clone());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = pf.clone().serialize()?;
    let tmp = path.with_extension("plist.part");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(pf)
}

#[cfg(all(feature = "usbmuxd", not(feature = "pair")))]
async fn pair_and_save(
    _provider: &UsbmuxdProvider,
    _addr: &UsbmuxdAddr,
    _tag: u32,
) -> Result<PairingFile, IdeviceError> {
    Err(IdeviceError::UnexpectedResponse("pairing support not built in".into()))
}
