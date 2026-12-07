# Local changes to idevice 0.1.68

This is idevice 0.1.68 from crates.io (MIT, https://github.com/jkcoxson/idevice)
with small additions that iPhone Link needs. Every addition is marked with
`// iphone-link:` in the source.

| File | Addition |
| --- | --- |
| `src/lib.rs` | `tls::upgrade_client_tls`: lockdown-style TLS on a raw service socket |
| `src/services/lockdown.rs` | `LockdownClient::get_developer_mode_status` |
| `src/services/cryptexd.rs` | `CRYPTEXD_SERVICE_NAME`, `DdiInstallProgress`, `CryptexdClient::install_with_progress`, `install_ddi_with_progress`; trace lines for each install step |
| `src/xpc/mod.rs` | `RemoteXpcClient::send_file_transfer_with_progress` (chunked upload) |
| `src/tss.rs` | `ENV_TSS_URL` override for the TSS endpoint (tests); 12 s per attempt, HTTPS fallback |
| `src/trace.rs` | `set_trace_hook`: milestone lines for the app's diagnostics |
| `src/http.rs` | IPv4-first connect with a per-address timeout, stop at the last chunk, trace lines |
| `src/xpc/http2/mod.rs` | trace line when a send waits more than 2 s for a WINDOW_UPDATE |
| `src/provider.rs` | `UsbmuxdProvider` pair record fallbacks: app record, system Lockdown file, then pair (Trust prompt) and save; `set_pair_record_dir` |
| `src/usbmuxd/mod.rs` | client identification fields; usbmuxd result code in pair record errors |
| `src/services/core_device/display_stream/hevc.rs` | public `vps`/`sps`/`pps`, `push_rtp`, `trim`, `dimensions` |
| `src/services/core_device/display_stream/ext.rs` | `FrameTrim`, HEVC SPS parsing, codec string, hvcC record, Annex-B splitting, RTCP helpers (PLI+FIR, RR+SDES, RR+SDES+REMB, SR parsing) |

To move to a newer idevice release, copy the new crate here and re-apply the
`// iphone-link:` additions.
