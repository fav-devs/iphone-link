//! Small blocking HTTP(S) download helper for the Developer Disk Image
//! downloader, built on idevice's HTTP/1.1 client (rustls for HTTPS).

use std::path::Path;
use std::time::Duration;

/// Downloads `url` to `dest`, writing a temporary file first and renaming it
/// into place so a partial download never looks complete.
///
/// `on_progress(downloaded, total)` is called before the request and once the
/// body has arrived. Runs the request on its own thread and runtime, so it is
/// safe to call from any context.
pub fn http_download_to_file_atomic(
    url: &str,
    dest: &Path,
    timeout_ms: u64,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    on_progress(0, None);
    let url_owned = url.to_string();
    let timeout = Duration::from_millis(timeout_ms.max(1_000));
    let body = std::thread::spawn(move || -> Result<Vec<u8>, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("runtime: {e}"))?;
        rt.block_on(async move {
            let res = tokio::time::timeout(
                timeout,
                idevice::http::HttpRequest::get(url_owned.clone())
                    .header("User-Agent", "iPhone-Link")
                    .send(),
            )
            .await
            .map_err(|_| format!("timed out after {} ms", timeout.as_millis()))?
            .map_err(|e| format!("request failed: {e}"))?;
            if res.status != 200 {
                return Err(format!("HTTP {} for {url_owned}", res.status));
            }
            Ok(res.body)
        })
    })
    .join()
    .map_err(|_| "download thread panicked".to_string())??;

    let total = body.len() as u64;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, &body).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename to {}: {e}", dest.display())
    })?;
    on_progress(total, Some(total));
    Ok(())
}
