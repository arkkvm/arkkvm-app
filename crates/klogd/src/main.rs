//! Standalone kernel log daemon (`arkkvm_klogd`).
//!
//! Follows `/dev/kmsg` through one persistent file descriptor and persists
//! kernel messages at info level and above (only `Debug` is dropped) to
//! `/userdata/arkkvm/logs/sys/kernel.log` with size-based rotation.
//! Supervision (respawn) is done by the init script `S12arkkvm_klogd`; the
//! daemon only exits after repeated unrecoverable I/O errors.
//!
//! The follower is split into two threads: the reader parses `/dev/kmsg` and
//! never touches a file, while a writer thread owns `FileRotate`, batches
//! records adaptively and persists the sequence state. This keeps a slow eMMC
//! write from blocking the ring drain (see plan §9).
//!
//! Design constraints from the kernel ABI (`kernel/printk/printk.c`, 5.10):
//! - one `read()` returns exactly one record; a 16 KiB buffer covers the
//!   kernel's 8 KiB `CONSOLE_EXT_LOG_MAX` maximum and avoids `-EINVAL`;
//! - `open()` starts at the oldest valid record, so reconnecting replays the
//!   ring and re-appends lines the daemon already wrote;
//! - on ring overflow `read()` returns `EPIPE`, moves the reader to the oldest
//!   surviving record and consumes nothing. The daemon therefore keeps reading
//!   that window ("drain-first") instead of reopening; `SEEK_END` is only used
//!   after repeated EPIPEs without progress, when the producer clearly outruns
//!   the reader and the backlog is being evicted while it is drained;
//! - sequence numbers are monotonic: gaps are accounted in the log and a
//!   replay after a restart is skipped. The last written sequence is kept in
//!   `/run/arkkvm_klogd.seq` (tmpfs is cleared on reboot, which matches the
//!   kernel sequence resetting on boot).

use std::collections::VecDeque;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write as _};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use file_rotate::compression::Compression;
use file_rotate::suffix::AppendCount;
use file_rotate::{ContentLimit, FileRotate};

const DEV_KMSG_PATH: &str = "/dev/kmsg";
const LOG_DIR: &str = "/userdata/arkkvm/logs/sys";
const LOG_FILE_NAME: &str = "kernel.log";
/// Last written kernel sequence number, used to skip the ring replay after a
/// daemon restart. /run is tmpfs: cleared on reboot, matching the kernel
/// sequence resetting on boot.
const SEQ_STATE_FILE: &str = "/run/arkkvm_klogd.seq";

/// Kernel records are capped at `CONSOLE_EXT_LOG_MAX` (8 KiB); a larger read
/// buffer guarantees one record per `read()` and never triggers `-EINVAL`.
const READ_BUF_SIZE: usize = 16 * 1024;

/// Low three bits of the kmsg priority field.
const LOGLEVEL_DEBUG: u8 = 7;

/// Single rotated file: 10 MiB by default; env `KLOGD_MAX_BYTES` can raise it,
/// clamped to the product cap of 20 MiB (requirement: 10–20 MB per file).
const DEFAULT_MAX_BYTES: usize = 10 * 1024 * 1024;
const MIN_MAX_BYTES: usize = 1024 * 1024;
const MAX_MAX_BYTES: usize = 20 * 1024 * 1024;

/// Same rotation scheme as `common::log::LogBuilder`: active file plus this
/// many rotated suffixes (`kernel.log`, `kernel.log.1` … `kernel.log.4`).
const MAX_ROTATED_COUNT: usize = 4;

/// Open retry: exponential backoff capped at 2s.
const OPEN_RETRY_INTERVAL: Duration = Duration::from_millis(500);
const OPEN_RETRY_INTERVAL_MAX: Duration = Duration::from_millis(2000);
/// Consecutive real I/O failures tolerated before exiting to the S12 respawn.
/// EPIPE, EINTR and EAGAIN are handled in-process and never count.
const CONSECUTIVE_ERROR_EXIT: u32 = 10;
/// Repeated errors are printed every N-th occurrence to avoid console spam.
const ERROR_LOG_EVERY_N: u32 = 10;
/// EPIPEs in a row with zero records read in between before giving up on the
/// surviving backlog and seeking to the end of the ring.
const EPIPE_RESYNC_THRESHOLD: u32 = 3;
/// Pause for an unexpected empty read / `EAGAIN` (a blocking fd normally
/// never produces either).
const READ_RETRY_INTERVAL: Duration = Duration::from_millis(5);
/// Single-instance lock (tmpfs /run: auto-released on reboot).
const LOCK_FILE: &str = "/run/arkkvm_klogd.lock";
/// Recheck interval while /userdata is not mounted yet.
const USERDATA_MOUNT_WAIT: Duration = Duration::from_millis(500);

/// Byte-bounded reader→writer queue. Only info+ records and markers enter it;
/// debug is dropped in the reader, so this is a few MB for realistic traffic.
/// A full queue applies backpressure to the reader instead of growing without
/// bound.
const WRITE_QUEUE_CAP_BYTES: usize = 4 * 1024 * 1024;
/// Coalesce queued records into one `write_all` once this much is pending.
/// Normal low-rate traffic still writes one record at a time, so the loss
/// window on a hard kill stays small.
const WRITE_BATCH_BYTES: usize = 64 * 1024;
/// Recheck /userdata mount and kernel.log existence this often (or after this
/// many records), instead of once per kept record. Markers and write failures
/// force an immediate check.
const GUARD_CHECK_INTERVAL: Duration = Duration::from_secs(1);
const GUARD_CHECK_EVENTS: u32 = 256;

/// std's stack-overflow handler reads `AT_MINSIGSTKSZ` via `getauxval`, which
/// the Rockchip uclibc-ng 1.0.31 toolchain does not export. Provide a shim so
/// the binary links; returning 0 makes std fall back to `SIGSTKSZ`, the same
/// behaviour std documents for kernels without the auxv entry.
#[unsafe(no_mangle)]
extern "C" fn getauxval(_type: usize) -> usize {
    0
}

/// One `/dev/kmsg` record: `priority,seq,usec,flags[,caller=…];payload`.
/// `text` borrows the read buffer; it is only converted to a `String` for
/// records that actually get written.
struct Record<'a> {
    level: u8,
    seq: u64,
    uptime_us: u64,
    text: &'a [u8],
}

/// Reader→writer event. `Marker` is written immediately (after flushing the
/// pending batch) so its relative order is preserved.
enum LogEvent {
    Record { seq: u64, line: String },
    Marker { line: String },
}

impl LogEvent {
    fn len(&self) -> usize {
        let line = match self {
            Self::Record { line, .. } | Self::Marker { line } => line,
        };
        line.len() + 64
    }
}

struct QueueInner {
    events: VecDeque<LogEvent>,
    bytes: usize,
    closed: bool,
}

/// Byte-bounded queue with blocking push/pop. Closing it wakes both sides so a
/// dead writer cannot leave the reader blocked forever.
struct EventQueue {
    inner: Mutex<QueueInner>,
    not_empty: Condvar,
    not_full: Condvar,
    cap_bytes: usize,
}

impl EventQueue {
    fn new(cap_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                events: VecDeque::new(),
                bytes: 0,
                closed: false,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            cap_bytes,
        }
    }

    fn push(&self, event: LogEvent) -> std::result::Result<(), ()> {
        let need = event.len();
        let mut inner = self.inner.lock().expect("klogd queue mutex poisoned");
        while inner.bytes + need > self.cap_bytes && !inner.closed {
            inner = self
                .not_full
                .wait(inner)
                .expect("klogd queue mutex poisoned");
        }
        if inner.closed {
            return Err(());
        }
        inner.bytes += need;
        inner.events.push_back(event);
        drop(inner);
        self.not_empty.notify_one();
        Ok(())
    }

    fn pop(&self) -> Option<LogEvent> {
        let mut inner = self.inner.lock().expect("klogd queue mutex poisoned");
        while inner.events.is_empty() && !inner.closed {
            inner = self
                .not_empty
                .wait(inner)
                .expect("klogd queue mutex poisoned");
        }
        let event = inner.events.pop_front();
        if let Some(event) = &event {
            inner.bytes -= event.len();
        }
        drop(inner);
        self.not_full.notify_one();
        event
    }

    fn try_pop(&self) -> Option<LogEvent> {
        let mut inner = self.inner.lock().expect("klogd queue mutex poisoned");
        let event = inner.events.pop_front();
        if let Some(event) = &event {
            inner.bytes -= event.len();
        }
        let popped = event.is_some();
        drop(inner);
        if popped {
            self.not_full.notify_one();
        }
        event
    }

    fn close(&self) {
        let mut inner = self.inner.lock().expect("klogd queue mutex poisoned");
        inner.closed = true;
        drop(inner);
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }
}

/// Closes the queue when the writer thread exits for any reason, including a
/// panic, so the reader's blocking `push` cannot hang forever.
struct CloseOnDrop(Arc<EventQueue>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn main() -> Result<()> {
    // Single-instance guard (held for the whole process lifetime).
    let _lock_guard = acquire_single_instance_lock()?;

    // Refuse to start writing before /userdata is mounted (S12 already waits
    // 30s; this is the last line of defense against logging into a rootfs
    // shadow directory on a slow first-boot fsck).
    let mut mount_wait_logs: u32 = 0;
    while !userdata_mounted() {
        mount_wait_logs += 1;
        throttled(mount_wait_logs, "waiting for /userdata to be mounted");
        thread::sleep(USERDATA_MOUNT_WAIT);
    }

    // The writer owns all file I/O; the reader below only parses and enqueues.
    let queue = Arc::new(EventQueue::new(WRITE_QUEUE_CAP_BYTES));
    let writer_queue = Arc::clone(&queue);
    thread::Builder::new()
        .name("klogd-writer".into())
        .spawn(move || writer_loop(writer_queue))?;

    // Session marker first: kernel.log is appended across reboots and the
    // uptime timestamp restarts at zero, so each daemon start must be visible.
    send_event(
        &queue,
        LogEvent::Marker {
            line: session_marker(),
        },
    )?;

    let mut last_seq = load_seq();
    let mut consecutive_errors: u32 = 0;
    let mut open_backoff = OPEN_RETRY_INTERVAL;
    let mut epipe_streak: u32 = 0;
    let mut buf = vec![0u8; READ_BUF_SIZE];
    let mut line = String::new();

    let mut reader = open_kmsg(&mut consecutive_errors, &mut open_backoff)?;

    loop {
        match reader.read(&mut buf) {
            Ok(0) => {
                // /dev/kmsg has no EOF; treat a zero-length read as transient.
                thread::sleep(READ_RETRY_INTERVAL);
            }
            Ok(n) => {
                // A record was consumed: this is the only event that resets the
                // real-error counter and the EPIPE streak.
                consecutive_errors = 0;
                epipe_streak = 0;

                let Some(record) = parse_record(&buf[..n]) else {
                    // The extended format is guaranteed by the kernel; if a
                    // record ever fails to parse, keep it visible instead of
                    // dropping it silently.
                    line.clear();
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let _ = writeln!(line, "klogd: unparsable kernel record: {}", raw.trim_end());
                    send_event(
                        &queue,
                        LogEvent::Marker {
                            line: std::mem::take(&mut line),
                        },
                    )?;
                    continue;
                };

                // Deduplicate the ring replay after a restart and account for
                // records the kernel dropped before we could read them.
                if let Some(last) = last_seq {
                    if record.seq <= last {
                        continue;
                    }
                    if record.seq > last.saturating_add(1) {
                        let lost = record.seq - last - 1;
                        line.clear();
                        let _ = writeln!(
                            line,
                            "klogd: lost {lost} kernel messages (ring buffer overflow)"
                        );
                        send_event(
                            &queue,
                            LogEvent::Marker {
                                line: std::mem::take(&mut line),
                            },
                        )?;
                    }
                }
                // Advance for filtered records too: the sequence reflects what
                // the daemon has consumed, not what reached the log file.
                last_seq = Some(record.seq);

                if record.level == LOGLEVEL_DEBUG {
                    continue;
                }
                format_record(&record, &mut line);
                send_event(
                    &queue,
                    LogEvent::Record {
                        seq: record.seq,
                        line: std::mem::take(&mut line),
                    },
                )?;
            }
            Err(e) => match e.kind() {
                // Ring buffer overflowed. The kernel has already repositioned
                // the reader at the oldest surviving record and consumed
                // nothing, so keep draining that window without sleeping or
                // reopening. Only when several EPIPEs happen with no successful
                // read in between is the producer permanently ahead: skip the
                // backlog to return to real time.
                ErrorKind::BrokenPipe => {
                    epipe_streak += 1;
                    if epipe_streak >= EPIPE_RESYNC_THRESHOLD {
                        if let Err(seek_err) = reader.seek(SeekFrom::End(0)) {
                            consecutive_errors += 1;
                            throttled(
                                consecutive_errors,
                                format!("kmsg follow: seek to end failed: {seek_err}"),
                            );
                            if consecutive_errors >= CONSECUTIVE_ERROR_EXIT {
                                bail!(
                                    "kmsg follow: giving up after {consecutive_errors} consecutive failures"
                                );
                            }
                            thread::sleep(open_backoff);
                            open_backoff =
                                open_backoff.saturating_mul(2).min(OPEN_RETRY_INTERVAL_MAX);
                            reader = open_kmsg(&mut consecutive_errors, &mut open_backoff)?;
                        }
                        epipe_streak = 0;
                    }
                }
                ErrorKind::Interrupted => {}
                ErrorKind::WouldBlock => thread::sleep(READ_RETRY_INTERVAL),
                _ => {
                    consecutive_errors += 1;
                    throttled(consecutive_errors, format!("kmsg follow: read error: {e}"));
                    if consecutive_errors >= CONSECUTIVE_ERROR_EXIT {
                        bail!("kmsg follow: giving up after {consecutive_errors} consecutive failures");
                    }
                    thread::sleep(open_backoff);
                    open_backoff = open_backoff.saturating_mul(2).min(OPEN_RETRY_INTERVAL_MAX);
                    reader = open_kmsg(&mut consecutive_errors, &mut open_backoff)?;
                    epipe_streak = 0;
                }
            },
        }
    }
}

/// Enqueue an event; an error means the writer thread is gone, so exit and let
/// S12 respawn the daemon with a fresh writer.
fn send_event(queue: &EventQueue, event: LogEvent) -> Result<()> {
    queue
        .push(event)
        .map_err(|()| anyhow!("klogd writer thread exited; cannot persist kernel log"))
}

fn writer_loop(queue: Arc<EventQueue>) {
    let _close_guard = CloseOnDrop(Arc::clone(&queue));
    let mut writer = match LogWriter::new() {
        Ok(writer) => writer,
        Err(e) => {
            eprintln!("klogd writer: init failed: {e}");
            return;
        }
    };

    let mut batch = String::new();
    let mut records: u32 = 0;
    let mut max_seq: Option<u64> = None;

    loop {
        // Block for one event, then coalesce whatever else is already queued.
        // Normal low-rate traffic writes one record per batch; bursts are
        // written with far fewer syscalls.
        let Some(first) = queue.pop() else {
            break;
        };
        handle_event(
            first,
            &mut writer,
            &mut batch,
            &mut records,
            &mut max_seq,
        );
        while let Some(event) = queue.try_pop() {
            handle_event(
                event,
                &mut writer,
                &mut batch,
                &mut records,
                &mut max_seq,
            );
            if batch.len() >= WRITE_BATCH_BYTES {
                break;
            }
        }
        writer.flush_batch(&mut batch, &mut records, &mut max_seq);
    }

    // Queue closed: flush whatever is left before the thread ends.
    writer.flush_batch(&mut batch, &mut records, &mut max_seq);
}

fn handle_event(
    event: LogEvent,
    writer: &mut LogWriter,
    batch: &mut String,
    records: &mut u32,
    max_seq: &mut Option<u64>,
) {
    match event {
        LogEvent::Record { seq, line } => {
            batch.push_str(&line);
            *records += 1;
            *max_seq = Some(seq);
        }
        LogEvent::Marker { line } => {
            // Markers must not be reordered behind pending records.
            writer.flush_batch(batch, records, max_seq);
            writer.write_marker(&line);
        }
    }
}

/// Write path owned by the writer thread. Guards are checked periodically
/// instead of per record; markers and failures force an immediate check.
struct LogWriter {
    rotator: FileRotate<AppendCount>,
    errors: u32,
    seq_errors: u32,
    last_guard: Instant,
    events_since_guard: u32,
    force_guard: bool,
}

impl LogWriter {
    fn new() -> Result<Self> {
        Ok(Self {
            rotator: open_rotator()?,
            errors: 0,
            seq_errors: 0,
            last_guard: Instant::now(),
            events_since_guard: 0,
            force_guard: true,
        })
    }

    /// Returns false when the current batch must be dropped (for example
    /// /userdata is unmounted). The check is cheap enough to run on every
    /// batch but only actually stats/proc-reads at the configured interval.
    fn ensure_ready(&mut self, force: bool) -> bool {
        let due = force
            || self.force_guard
            || self.last_guard.elapsed() >= GUARD_CHECK_INTERVAL
            || self.events_since_guard >= GUARD_CHECK_EVENTS;
        if !due {
            return true;
        }
        self.force_guard = false;
        self.last_guard = Instant::now();
        self.events_since_guard = 0;

        // 写前守卫（顺序重要）：
        // 1. /userdata 必须仍在挂载——未挂载时重建会把目录建到 rootfs 上；
        // 2. kernel.log 必须仍存在——目录在而文件被单独 rm 时，写打开的
        //    FD 会"成功"但数据进入 unlink 的孤儿 inode，直到轮转 rename
        //    失败才被发现。
        if !userdata_mounted() {
            self.errors += 1;
            throttled(self.errors, "log unavailable: /userdata not mounted");
            thread::sleep(USERDATA_MOUNT_WAIT);
            // Recheck on the next batch: never write into a rootfs shadow dir.
            self.force_guard = true;
            return false;
        }
        if fs::metadata(log_path()).is_err() {
            self.errors += 1;
            throttled(self.errors, "kernel.log missing, recreating");
            if !self.reopen() {
                self.force_guard = true;
                return false;
            }
        }
        true
    }

    fn write_batch(&mut self, bytes: &[u8], records: u32) -> bool {
        self.events_since_guard = self.events_since_guard.saturating_add(records);
        if !self.ensure_ready(false) {
            return false;
        }
        match self.rotator.write_all(bytes) {
            Ok(()) => {
                self.errors = 0;
                true
            }
            Err(e) => {
                self.errors += 1;
                throttled(self.errors, format!("log write failed: {e}"));
                self.force_guard = true;
                self.reopen();
                false
            }
        }
    }

    fn write_marker(&mut self, line: &str) -> bool {
        if !self.ensure_ready(true) {
            return false;
        }
        match self.rotator.write_all(line.as_bytes()) {
            Ok(()) => {
                self.errors = 0;
                true
            }
            Err(e) => {
                self.errors += 1;
                throttled(self.errors, format!("log write failed: {e}"));
                self.force_guard = true;
                self.reopen();
                false
            }
        }
    }

    fn flush_batch(
        &mut self,
        batch: &mut String,
        records: &mut u32,
        max_seq: &mut Option<u64>,
    ) {
        if batch.is_empty() {
            *records = 0;
            *max_seq = None;
            return;
        }
        let wrote = self.write_batch(batch.as_bytes(), *records);
        if wrote {
            if let Some(seq) = max_seq.take() {
                persist_seq(seq, &mut self.seq_errors);
            }
        }
        batch.clear();
        *records = 0;
        *max_seq = None;
    }

    fn reopen(&mut self) -> bool {
        match open_rotator() {
            Ok(rotator) => {
                self.rotator = rotator;
                true
            }
            Err(e) => {
                throttled(self.errors, format!("log reopen failed: {e}"));
                false
            }
        }
    }
}

/// Parse `priority,seq,usec,flags[,caller=…];payload`. Only the first three
/// header fields are used; the optional caller field and the dict lines after
/// the message (` SUBSYSTEM=…`, ` DEVICE=…`) are preserved in `text`.
fn parse_record(bytes: &[u8]) -> Option<Record<'_>> {
    let semicolon = bytes.iter().position(|&b| b == b';')?;
    let mut fields = bytes[..semicolon].split(|&b| b == b',');

    let priority: u32 = std::str::from_utf8(fields.next()?).ok()?.trim().parse().ok()?;
    let seq: u64 = std::str::from_utf8(fields.next()?).ok()?.trim().parse().ok()?;
    let uptime_us: u64 = std::str::from_utf8(fields.next()?).ok()?.trim().parse().ok()?;

    let mut text = &bytes[semicolon + 1..];
    // Every record is newline-terminated (dict lines too); drop exactly one so
    // the formatter can own the line terminator.
    if text.last() == Some(&b'\n') {
        text = &text[..text.len() - 1];
    }

    Some(Record {
        level: (priority & 0x7) as u8,
        seq,
        uptime_us,
        text,
    })
}

/// dmesg-style line: `[   uptime.usec] level: message`.
fn format_record(record: &Record<'_>, out: &mut String) {
    out.clear();
    let secs = record.uptime_us / 1_000_000;
    let micros = record.uptime_us % 1_000_000;
    let _ = write!(
        out,
        "[{:>9}.{:06}] {}: ",
        secs,
        micros,
        level_name(record.level)
    );
    out.push_str(&String::from_utf8_lossy(record.text));
    out.push('\n');
}

fn level_name(level: u8) -> &'static str {
    match level {
        0 => "emerg",
        1 => "alert",
        2 => "crit",
        3 => "err",
        4 => "warn",
        5 => "notice",
        6 => "info",
        7 => "debug",
        _ => "unknown",
    }
}

/// Print repeated errors every N-th occurrence (the first one always prints),
/// so a pathological flood does not spam the console log.
fn throttled(occurrence: u32, msg: impl std::fmt::Display) {
    if occurrence == 1 || occurrence % ERROR_LOG_EVERY_N == 0 {
        eprintln!("{msg} (consecutive failure #{occurrence})");
    }
}

fn log_path() -> String {
    format!("{LOG_DIR}/{LOG_FILE_NAME}")
}

/// True when /userdata is a real mount point. Before it mounts, `LOG_DIR`
/// would be created on the rootfs and its writes shadowed by the real mount
/// later — so the daemon refuses to write until it is actually there.
fn userdata_mounted() -> bool {
    fs::read_to_string("/proc/mounts")
        .map(|m| m.lines().any(|l| l.split_whitespace().nth(1) == Some("/userdata")))
        .unwrap_or(false)
}

/// Hold an exclusive lock for the whole process lifetime so a second instance
/// (S12 pidfile race, or a manual run without stopping S12) exits instead of
/// interleaving writes and fighting over rotation renames.
fn acquire_single_instance_lock() -> Result<fs::File> {
    let _ = fs::create_dir_all("/run");
    let file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(LOCK_FILE)?;
    if let Err(e) = file.try_lock() {
        bail!("another arkkvm_klogd instance holds {LOCK_FILE}: {e}");
    }
    Ok(file)
}

fn open_kmsg(consecutive_errors: &mut u32, backoff: &mut Duration) -> Result<fs::File> {
    loop {
        match fs::File::open(DEV_KMSG_PATH) {
            Ok(file) => {
                // Backoff is a retry delay, not a failure counter: reset it on
                // success, but let only a successful read clear the counter.
                *backoff = OPEN_RETRY_INTERVAL;
                return Ok(file);
            }
            Err(e) => {
                *consecutive_errors += 1;
                throttled(
                    *consecutive_errors,
                    format!("kmsg follow: open {DEV_KMSG_PATH} failed: {e}"),
                );
                if *consecutive_errors >= CONSECUTIVE_ERROR_EXIT {
                    bail!(
                        "kmsg follow: giving up after {} consecutive failures",
                        *consecutive_errors
                    );
                }
                thread::sleep(*backoff);
                *backoff = backoff.saturating_mul(2).min(OPEN_RETRY_INTERVAL_MAX);
            }
        }
    }
}

fn open_rotator() -> Result<FileRotate<AppendCount>> {
    fs::create_dir_all(LOG_DIR)?;
    let max_bytes = env::var("KLOGD_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DEFAULT_MAX_BYTES)
        .clamp(MIN_MAX_BYTES, MAX_MAX_BYTES);
    let path = log_path();
    Ok(FileRotate::new(
        path,
        AppendCount::new(MAX_ROTATED_COUNT),
        ContentLimit::Bytes(max_bytes),
        Compression::None,
        None,
    ))
}

/// Load the last written sequence number; missing or corrupt state is treated
/// as a first boot (the ring replay is captured once).
fn load_seq() -> Option<u64> {
    fs::read_to_string(SEQ_STATE_FILE)
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Persist atomically: a half-written file would look like a corrupt state and
/// cause a duplicate replay on the next restart.
fn persist_seq(seq: u64, errors: &mut u32) {
    let tmp = format!("{SEQ_STATE_FILE}.tmp");
    let result = fs::write(&tmp, format!("{seq}\n")).and_then(|()| fs::rename(&tmp, SEQ_STATE_FILE));
    match result {
        Ok(()) => *errors = 0,
        Err(e) => {
            *errors += 1;
            throttled(*errors, format!("seq state write failed: {e}"));
        }
    }
}

/// `===== arkkvm_klogd start: kernel <version>, boot <boot_id>, uptime <s> =====`
fn session_marker() -> String {
    let version = kernel_version();
    let boot_id = read_trimmed("/proc/sys/kernel/random/boot_id").unwrap_or_else(|| "unknown".into());
    let uptime = uptime_seconds();
    format!("===== arkkvm_klogd start: kernel {version}, boot {boot_id}, uptime {uptime:.6} =====\n")
}

fn kernel_version() -> String {
    read_trimmed("/proc/sys/kernel/osrelease")
        .or_else(|| {
            fs::read_to_string("/proc/version")
                .ok()
                .map(|s| s.lines().next().unwrap_or_default().trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn read_trimmed(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn uptime_seconds() -> f64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0)
}
