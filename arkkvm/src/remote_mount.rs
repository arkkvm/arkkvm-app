use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use once_cell::sync::Lazy;
use parking_lot::{Condvar, Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tracing::{debug, trace, warn};

use crate::hardware::usb::storage::{
    WebRtcReadHandler, clear_webrtc_read_handler_for_session, set_webrtc_read_handler,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskReadRequest {
    #[serde(rename = "Start")]
    start: u64,
    #[serde(rename = "End")]
    end: u64,
}

const INBOUND_HEADER_LEN: usize = 16;

const READ_TIMEOUT: Duration = Duration::from_secs(5);

type SendTextFn = dyn Fn(&str) -> Result<()> + Send + Sync + 'static;

struct Transport {
    /// Session that currently owns the disk bridge / sender.
    owner: RwLock<Option<String>>,
    sender: RwLock<Option<Arc<SendTextFn>>>,
    state: Mutex<InFlight>,
    cv: Condvar,
}

#[derive(Default)]
struct InFlight {
    in_flight: bool,
    buf: Vec<u8>,
}

static TRANSPORT: Lazy<Transport> = Lazy::new(|| Transport {
    owner: RwLock::new(None),
    sender: RwLock::new(None),
    state: Mutex::new(InFlight::default()),
    cv: Condvar::new(),
});

pub fn webrtc_disk_set_sender(session_id: String, f: Arc<SendTextFn>) {
    *TRANSPORT.owner.write() = Some(session_id.clone());
    *TRANSPORT.sender.write() = Some(f);
    debug!("webrtc disk sender installed for session {}", session_id);
}

/// Clear sender only when `session_id` still owns the bridge.
pub fn webrtc_disk_clear_sender(session_id: &str) {
    let mut owner = TRANSPORT.owner.write();
    if owner.as_deref() != Some(session_id) {
        debug!(
            "skip clear webrtc disk sender: owner={:?} closer={}",
            owner.as_deref(),
            session_id
        );
        return;
    }
    *owner = None;
    drop(owner);
    *TRANSPORT.sender.write() = None;
    debug!("webrtc disk sender cleared for session {}", session_id);
}

/// Append inbound disk data only when it belongs to the current owner session.
pub fn webrtc_disk_on_message(session_id: &str, payload: &[u8]) {
    if TRANSPORT.owner.read().as_deref() != Some(session_id) {
        debug!(
            "ignore webrtc disk message from non-owner session {}",
            session_id
        );
        return;
    }

    let mut data = payload;
    if data.len() >= INBOUND_HEADER_LEN {
        data = &data[INBOUND_HEADER_LEN..];
    } else {
        warn!("webrtc disk message too short to trim header, len={}", data.len());
    }

    let mut st = TRANSPORT.state.lock();
    st.buf.extend_from_slice(data);
    TRANSPORT.cv.notify_all();
    trace!("webrtc disk inbound appended, buffered={}", st.buf.len());
}

struct WebRtcBridge;

impl WebRtcBridge {
    fn new() -> Self {
        Self
    }
}

impl WebRtcReadHandler for WebRtcBridge {
    fn read(&self, offset: i64, size: i64) -> Result<Vec<u8>> {
        if offset < 0 || size <= 0 {
            return Err(anyhow!("invalid range"));
        }
        let start = offset as u64;
        let end = start + size as u64;
        let need = (end - start) as usize;

        // Snapshot sender
        let sender =
            TRANSPORT.sender.read().clone().ok_or_else(|| anyhow!("disk channel not ready"))?;

        {
            let mut st = TRANSPORT.state.lock();
            if st.in_flight {
                return Err(anyhow!("concurrent disk read not supported"));
            }
            st.in_flight = true;
            st.buf.clear();
        }

        let req = DiskReadRequest { start, end };
        let text = serde_json::to_string(&req).context("serialize DiskReadRequest")?;
        sender(&text).context("send webrtc disk request")?;
        trace!("webrtc disk request sent: {}", text);

        let deadline = Instant::now() + READ_TIMEOUT;
        let mut out = Vec::with_capacity(need);
        {
            let mut st = TRANSPORT.state.lock();
            while st.buf.len() < need {
                let now = Instant::now();
                if now >= deadline {
                    st.in_flight = false;
                    return Err(anyhow!("timeout waiting for webrtc disk data"));
                }
                let remain = deadline.saturating_duration_since(now);
                let waited = TRANSPORT.cv.wait_for(&mut st, remain);
                if waited.timed_out() {
                    st.in_flight = false;
                    return Err(anyhow!("timeout waiting for webrtc disk data"));
                }
            }
            out.extend_from_slice(&st.buf[..need]);
            st.buf.drain(..need);
            st.in_flight = false;
        }

        Ok(out)
    }
}

pub fn install_webrtc_disk_bridge(session_id: &str) {
    set_webrtc_read_handler(session_id, Some(Arc::new(WebRtcBridge::new())));
    debug!("webrtc disk bridge installed for session {}", session_id);
}

pub fn clear_webrtc_disk_bridge(session_id: &str) {
    webrtc_disk_clear_sender(session_id);
    clear_webrtc_read_handler_for_session(session_id);
}
