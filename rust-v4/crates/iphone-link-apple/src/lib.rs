pub mod compat;
pub mod airplay;
pub mod amfi;
pub mod app_paths;
pub mod connection;
pub mod ddi;
pub mod diag_log;
pub mod hid;
pub mod link;
pub mod live_output;
pub mod mirror;
pub mod models;
pub mod devtools;
pub mod wda_agent;
pub mod mp4_mux;
pub mod recorder;
pub mod motion;
pub mod physical_stream;
pub mod rp_wifi_tls;
pub mod stream;
pub mod tunnel;
pub mod usbmux;
pub mod watch;
pub mod wifi;
pub mod wifi_discovery;
pub mod win_cng;
pub mod win_http;

/// XPC and HTTP/2 wire helpers for the mock-device tests.
#[cfg(test)]
pub(crate) mod test_xpc {
    pub(crate) use crate::physical_stream::{
        build_xpc_wrapper, decode_xpc_object, XpcVal, XPC_FLAG_ALWAYS_SET, XPC_FLAG_DATA_PRESENT,
        XPC_FLAG_INIT_HANDSHAKE, XPC_FLAG_WANTING_REPLY,
    };

    pub(crate) const XPC_FLAG_REPLY: u32 = 0x0002_0000;

    pub(crate) fn build_h2_frame(ftype: u8, flags: u8, stream_id: u32, payload: &[u8]) -> Vec<u8> {
        crate::physical_stream::h2_frame(ftype, flags, stream_id, payload)
    }
}
