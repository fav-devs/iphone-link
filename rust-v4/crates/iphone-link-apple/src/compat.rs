//! Small helpers that map this crate onto the public crates.io releases of
//! `plist` and `idevice`.

use idevice::pairing_file::PairingFile;

/// Serializes a plist value as XML.
pub fn plist_xml(value: &plist::Value) -> Result<Vec<u8>, plist::Error> {
    let mut out = Vec::new();
    value.to_writer_xml(&mut out)?;
    Ok(out)
}

/// Serializes a plist value as a binary `bplist00`.
pub fn plist_bplist(value: &plist::Value) -> Result<Vec<u8>, plist::Error> {
    let mut out = Vec::new();
    value.to_writer_binary(&mut out)?;
    Ok(out)
}

/// The system lockdown folder where iTunes / Apple Devices keep pair records.
pub fn lockdown_dir() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ALLUSERSPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\ProgramData"));
        base.join("Apple").join("Lockdown")
    }
    #[cfg(target_os = "macos")]
    {
        std::path::PathBuf::from("/var/db/lockdown")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::path::PathBuf::from("/var/lib/lockdown")
    }
}

/// Loads the pair record for `udid` from the system lockdown folder.
pub fn load_lockdown_pairing(udid: &str) -> Option<PairingFile> {
    let udid = udid.trim();
    if udid.is_empty() || udid.contains(['/', '\\', '.']) {
        return None;
    }
    PairingFile::read_from_file(lockdown_dir().join(format!("{udid}.plist"))).ok()
}
