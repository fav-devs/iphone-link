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

/// Folder for pair records this app creates by pairing with an iPhone.
pub fn app_pair_record_dir() -> std::path::PathBuf {
    crate::app_paths::resolve_app_data_dir().join("pair_records")
}

/// Loads the pair record for `udid` from the app's own records, then from the
/// system lockdown folder.
pub fn load_lockdown_pairing(udid: &str) -> Option<PairingFile> {
    let udid = udid.trim();
    if udid.is_empty() || udid.contains(['/', '\\', '.']) {
        return None;
    }
    let name = format!("{udid}.plist");
    PairingFile::read_from_file(app_pair_record_dir().join(&name))
        .or_else(|_| PairingFile::read_from_file(lockdown_dir().join(&name)))
        .ok()
}
