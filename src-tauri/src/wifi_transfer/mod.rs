//! Wi-Fi transfer: send a Forge or selected notes straight to another device
//! on the same local network, with no server or iCloud in between.
//!
//! The payload is exactly the archive Export Forge writes, and the receiver
//! hands it to the same preview and New / Merge / Replace import, so only the
//! transport lives here. A receiver listens only while its sheet is open,
//! serves one sender at a time, admits peers on local addresses only, and
//! writes nothing until its user accepts what the sender offered. The wire
//! format and key agreement are in `protocol.rs`; docs/WIFI_TRANSFER.md has
//! the threat model.

pub(crate) mod discovery;
mod lan;
pub(crate) mod protocol;

use crate::commands::export_import::{self, Outcome, Transfer, MAX_ARCHIVE_FILE_BYTES};
use crate::types::ImportResult;
use protocol::{Channel, Kind, ProtoError, Refusal, Timed, CHUNK, SESSION_LEN};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The only webview that may use Wi-Fi transfer or hear its status.
const MAIN: &str = "main";
/// Status channels kept open at once; the oldest is dropped beyond this.
const MAX_WATCHERS: usize = 8;
const MAX_ATTEMPTS: u8 = 3;
#[cfg(not(test))]
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(test)]
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const DECISION_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a frame that arrives while the receiver decides may take: only a
/// short Cancel is expected then.
#[cfg(not(test))]
const FRAME_GRACE: Duration = Duration::from_secs(2);
#[cfg(test)]
const FRAME_GRACE: Duration = Duration::from_millis(500);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const ACK_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_OFFER: usize = 4096;
const PROGRESS_STEP: u64 = 256 * 1024;
const DEVICES: [&str; 5] = ["Mac", "Windows PC", "Linux PC", "iPhone", "iPad"];
const LABEL_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const WORK_PREFIX: &str = "moldavite-wifi-";

pub(crate) fn valid_session_hex(id: &str) -> bool {
    id.len() == SESSION_LEN * 2 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn session_hex(session: &[u8; SESSION_LEN]) -> String {
    session.iter().map(|b| format!("{b:02x}")).collect()
}

fn session_bytes(id: &str) -> Option<[u8; SESSION_LEN]> {
    if !valid_session_hex(id) {
        return None;
    }
    let mut out = [0; SESSION_LEN];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Peer-supplied text shown to the user: no control or direction-override
/// characters, so a label cannot disguise itself as another device.
pub(crate) fn clean_label(raw: &str) -> String {
    let label: String = raw
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(40)
        .collect();
    let label = label.trim();
    if label.is_empty() {
        "Unknown device".into()
    } else {
        label.into()
    }
}

fn device_label(device: &str, random: &[u8]) -> String {
    let device = DEVICES
        .iter()
        .find(|d| **d == device)
        .copied()
        .unwrap_or("Device");
    let tag: String = random
        .iter()
        .take(4)
        .map(|b| LABEL_ALPHABET[usize::from(b % 32)] as char)
        .collect();
    format!("{device} {tag}")
}

/// Private and link-local ranges plus loopback. Carrier-grade NAT and VPN
/// overlay ranges (100.64/10) are not the local network and are refused.
pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_local(v4.into()),
            None => {
                let first = v6.segments()[0];
                v6.is_loopback() || first & 0xffc0 == 0xfe80 || first & 0xfe00 == 0xfc00
            }
        },
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Offer {
    pub(crate) sender: String,
    pub(crate) name: String,
    pub(crate) selection: bool,
    pub(crate) counts: ImportResult,
    pub(crate) size: u64,
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Phase {
    Preparing,
    Listening,
    Connecting,
    Offer,
    Waiting,
    Transferring,
    Done,
    Failed,
    Cancelled,
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FailureKind {
    WrongCode,
    TooManyAttempts,
    Gone,
    Declined,
    TooLarge,
    Permission,
    Timeout,
    Network,
    Invalid,
    Stale,
    Disk,
    Cancelled,
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct Failure {
    pub(crate) kind: FailureKind,
    pub(crate) message: String,
}

impl Failure {
    fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

fn cancelled() -> Failure {
    Failure::new(FailureKind::Cancelled, "Transfer cancelled.")
}

fn wire_failure(error: ProtoError, other: &str) -> Failure {
    match error {
        ProtoError::Closed
        | ProtoError::Truncated
        | ProtoError::Refused(Refusal::Closed)
        | ProtoError::Io(
            ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected
            | ErrorKind::UnexpectedEof,
        ) => Failure::new(
            FailureKind::Gone,
            format!("{other} stopped the transfer or went away."),
        ),
        ProtoError::Io(ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
            Failure::new(FailureKind::Timeout, format!("{other} stopped responding."))
        }
        ProtoError::Io(kind) => {
            Failure::new(FailureKind::Network, format!("Network error: {kind}"))
        }
        ProtoError::WrongCode { remaining: 0 } => Failure::new(
            FailureKind::TooManyAttempts,
            "Wrong code. The receiving device needs to start again for a new code.",
        ),
        ProtoError::WrongCode { remaining } => Failure::new(
            FailureKind::WrongCode,
            format!(
                "Wrong code. {remaining} {} left.",
                if remaining == 1 { "try" } else { "tries" }
            ),
        ),
        ProtoError::Refused(Refusal::Stale) => Failure::new(
            FailureKind::Stale,
            format!("{other} is no longer receiving. Ask it to start again."),
        ),
        ProtoError::Refused(Refusal::Version) => Failure::new(
            FailureKind::Invalid,
            "Update Moldavite on both devices to the same version.",
        ),
        ProtoError::Refused(Refusal::Busy) => Failure::new(
            FailureKind::Network,
            format!("{other} is busy with another transfer."),
        ),
        ProtoError::Oversized
        | ProtoError::Malformed
        | ProtoError::Tampered
        | ProtoError::Unexpected
        | ProtoError::Refused(Refusal::WrongCode) => Failure::new(
            FailureKind::Invalid,
            "The transfer was interrupted or altered, so nothing was saved.",
        ),
    }
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReceiveView {
    /// Names this receive session on screen. Unrelated to the code and to
    /// the advertised session id.
    pub(crate) session: String,
    pub(crate) phase: Phase,
    /// Shown only until a sender pairs or the session ends.
    pub(crate) code: Option<String>,
    pub(crate) label: String,
    pub(crate) attempts_left: u8,
    pub(crate) offer: Option<Offer>,
    /// Names the offer on screen; a decision must quote it.
    pub(crate) offer_id: Option<String>,
    pub(crate) done: u64,
    pub(crate) error: Option<Failure>,
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SendView {
    pub(crate) phase: Phase,
    pub(crate) peer: String,
    pub(crate) done: u64,
    pub(crate) total: u64,
    pub(crate) error: Option<Failure>,
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct PeerView {
    pub(crate) id: String,
    pub(crate) label: String,
}

#[derive(serde::Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    /// Grows with every change, so the webview can tell a stale snapshot or a
    /// late event from the current state.
    pub(crate) revision: u64,
    pub(crate) receive: Option<ReceiveView>,
    pub(crate) send: Option<SendView>,
    pub(crate) browsing: bool,
    pub(crate) peers: Vec<PeerView>,
    pub(crate) browse_error: Option<String>,
    pub(crate) received: Option<Offer>,
}

/// A private directory under the app cache, removed when dropped.
struct WorkDir(PathBuf);

impl WorkDir {
    fn create(cache: &Path, kind: &str) -> Result<Self, Failure> {
        let disk = |e: std::io::Error| Failure::new(FailureKind::Disk, e.to_string());
        std::fs::create_dir_all(cache).map_err(disk)?;
        let path = cache.join(format!(
            "{WORK_PREFIX}{kind}-{:032x}",
            rand::random::<u128>()
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(disk)?;
        Ok(Self(path))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Removes received or outgoing archives a previous run left behind.
pub(crate) fn sweep(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(WORK_PREFIX)
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

struct ReceivedArchive {
    #[allow(dead_code)]
    dir: WorkDir,
    file: PathBuf,
}

/// Cancelling shuts the live socket down, which wakes any blocked read or
/// write at once instead of waiting out its timeout.
#[derive(Default)]
struct Cancel {
    flag: AtomicBool,
    stream: Mutex<Option<TcpStream>>,
    failure: Mutex<Option<Failure>>,
}

impl Cancel {
    /// Ends the session because of `failure`, which the worker reports once
    /// it has stopped, rather than as a plain cancellation.
    fn fail(&self, failure: Failure) {
        self.failure.lock().unwrap().get_or_insert(failure);
        self.cancel();
    }

    fn failure(&self) -> Option<Failure> {
        self.failure.lock().unwrap().clone()
    }

    fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        if let Some(stream) = self.stream.lock().unwrap().take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    fn cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    /// Lets go of the session's socket, so the peer sees it close as soon as
    /// the worker drops its own handle.
    fn detach(&self) {
        self.stream.lock().unwrap().take();
    }

    fn attach(&self, stream: &TcpStream) {
        let mut slot = self.stream.lock().unwrap();
        *slot = stream.try_clone().ok();
        if self.cancelled() {
            if let Some(stream) = slot.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

fn prepare_stream(stream: &TcpStream, timeout: Duration) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    // On iOS the Rust code runs inside an app whose entry point is not Rust's,
    // so SIGPIPE is not ignored and a write to a closed socket would kill it.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    unsafe {
        use std::os::fd::AsRawFd;
        let on: libc::c_int = 1;
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_NOSIGPIPE,
            &on as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
    Ok(())
}

struct Session {
    cancel: Arc<Cancel>,
    decisions: Option<mpsc::Sender<bool>>,
    thread: Option<JoinHandle<()>>,
    #[cfg(test)]
    peer: Option<discovery::Peer>,
}

impl Session {
    fn stop(&mut self) {
        self.cancel.cancel();
        self.decisions = None;
    }

    fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

type Notify = Box<dyn Fn(&Status) + Send + Sync>;

struct Shared {
    status: Mutex<Status>,
    peers: Mutex<Vec<discovery::Peer>>,
    received: Mutex<Option<ReceivedArchive>>,
    notify: Notify,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut Status)) {
        let snapshot = {
            let mut status = self.status.lock().unwrap();
            change(&mut status);
            status.revision += 1;
            status.clone()
        };
        (self.notify)(&snapshot);
    }

    fn receive(&self, change: impl FnOnce(&mut ReceiveView)) {
        self.update(|status| {
            if let Some(view) = status.receive.as_mut() {
                change(view);
            }
        });
    }

    fn send(&self, change: impl FnOnce(&mut SendView)) {
        self.update(|status| {
            if let Some(view) = status.send.as_mut() {
                change(view);
            }
        });
    }
}

#[derive(Default)]
struct Control {
    receive: Option<Session>,
    send: Option<Session>,
    browser: Option<discovery::Browser>,
    /// Held by a start while it waits for the last session to end, so a
    /// second start can't take the slot in the meantime.
    starting: bool,
}

pub(crate) struct WifiTransfer {
    shared: Arc<Shared>,
    control: Mutex<Control>,
}

pub(crate) struct SendJob {
    pub(crate) notes: PathBuf,
    pub(crate) cache: PathBuf,
    pub(crate) selection: Option<Vec<String>>,
    pub(crate) device: String,
    pub(crate) pin: crate::folder_forges::Pin,
}

impl WifiTransfer {
    pub(crate) fn new(notify: Notify) -> Self {
        Self {
            shared: Arc::new(Shared {
                status: Mutex::new(Status::default()),
                peers: Mutex::new(Vec::new()),
                received: Mutex::new(None),
                notify,
            }),
            control: Mutex::new(Control::default()),
        }
    }

    pub(crate) fn status(&self) -> Status {
        self.shared.status.lock().unwrap().clone()
    }

    /// The control lock with no session running. A session whose outcome is
    /// already reported, or that was cancelled, ends within moments, so it is
    /// stopped and waited for rather than reported as busy. The wait happens
    /// with the lock released, so Stop and status calls are never blocked
    /// behind a worker, and the slot stays reserved for this caller.
    fn idle_control(&self) -> Result<std::sync::MutexGuard<'_, Control>, String> {
        let settled = |phase: Option<Phase>| {
            phase.is_none_or(|p| matches!(p, Phase::Done | Phase::Failed | Phase::Cancelled))
        };
        let mut reserved = false;
        loop {
            let mut control = self.control.lock().unwrap();
            if control.starting && !reserved {
                return Err("A Wi-Fi transfer is already starting".into());
            }
            control.starting = false;
            let status = self.status();
            let mut ending = Vec::new();
            let Control { receive, send, .. } = &mut *control;
            for (slot, phase) in [
                (receive, status.receive.map(|v| v.phase)),
                (send, status.send.map(|v| v.phase)),
            ] {
                let Some(session) = slot.as_mut() else {
                    continue;
                };
                if !session.finished() && !settled(phase) && !session.cancel.cancelled() {
                    return Err("A Wi-Fi transfer is already in progress".into());
                }
                session.stop();
                ending.extend(slot.take());
            }
            if ending.is_empty() {
                return Ok(control);
            }
            control.starting = true;
            reserved = true;
            drop(control);
            for session in ending {
                session.join();
            }
        }
    }

    pub(crate) fn start_receiving(
        &self,
        device: &str,
        cache: PathBuf,
        advertise: bool,
    ) -> Result<Status, String> {
        self.start_receiving_with(device, cache, |id, label, port, on_error| {
            if !advertise {
                return Ok(None);
            }
            let advertisement = discovery::advertise(id, label, port, on_error)?;
            Ok(Some(Box::new(advertisement) as Box<dyn Send>))
        })
    }

    fn start_receiving_with(
        &self,
        device: &str,
        cache: PathBuf,
        advertise: impl FnOnce(
            &str,
            &str,
            u16,
            discovery::OnError,
        ) -> Result<Option<Box<dyn Send>>, String>,
    ) -> Result<Status, String> {
        let mut control = self.idle_control()?;
        control.browser = None;
        self.discard_received();
        let listener = TcpListener::bind(("0.0.0.0", 0))
            .map_err(|e| format!("Cannot listen on the local network: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let session: [u8; SESSION_LEN] = rand::random();
        let id = session_hex(&session);
        let label = device_label(device, &session);
        let code = protocol::new_code();
        let shared = self.shared.clone();
        let cancel = Arc::new(Cancel::default());
        let stop = cancel.clone();
        let advertisement = advertise(
            &id,
            &label,
            port,
            Arc::new(move |message: String| {
                let kind = if message == discovery::PERMISSION_DENIED {
                    FailureKind::Permission
                } else {
                    FailureKind::Network
                };
                stop.fail(Failure::new(kind, message));
            }),
        )?;
        self.shared.update(|status| {
            status.browsing = false;
            status.peers.clear();
            status.send = None;
            status.receive = Some(ReceiveView {
                session: format!("{:032x}", rand::random::<u128>()),
                phase: Phase::Listening,
                code: Some(code.to_string()),
                label: label.clone(),
                attempts_left: MAX_ATTEMPTS,
                offer: None,
                offer_id: None,
                done: 0,
                error: None,
            });
        });
        let (decide, decisions) = mpsc::channel();
        let ctx = ReceiverCtx {
            shared,
            cancel: cancel.clone(),
            decisions,
            cache,
        };
        let thread = std::thread::spawn(move || {
            let result = receive(&ctx, listener, advertisement, session, code);
            ctx.cancel.detach();
            ctx.shared.receive(|view| {
                view.code = None;
                view.offer = None;
                view.offer_id = None;
            });
            ctx.shared.receive(|view| match result {
                Ok(()) => view.phase = Phase::Done,
                Err(_) if ctx.cancel.failure().is_some() => {
                    view.phase = Phase::Failed;
                    view.error = ctx.cancel.failure();
                }
                Err(_) if ctx.cancel.cancelled() => view.phase = Phase::Cancelled,
                Err(failure) => {
                    view.phase = if failure.kind == FailureKind::Cancelled {
                        Phase::Cancelled
                    } else {
                        Phase::Failed
                    };
                    view.error = Some(failure);
                }
            });
        });
        control.receive = Some(Session {
            cancel,
            decisions: Some(decide),
            thread: Some(thread),
            #[cfg(test)]
            peer: Some(discovery::Peer {
                id,
                label,
                host: "127.0.0.1".into(),
                port,
                addrs: vec![(
                    SocketAddr::from(([127, 0, 0, 1], port)),
                    lan::Lan::current().loopback_index(),
                )],
            }),
        });
        Ok(self.status())
    }

    pub(crate) fn stop_receiving(&self) {
        let mut control = self.control.lock().unwrap();
        if let Some(session) = control.receive.as_mut() {
            session.stop();
        }
    }

    /// Answers the offer on screen, once. A decision sent before an offer
    /// arrives, for another offer, or a second time is refused.
    pub(crate) fn decide(&self, offer_id: &str, accept: bool) -> Result<(), String> {
        let mut control = self.control.lock().unwrap();
        let showing = self.status().receive.is_some_and(|view| {
            view.phase == Phase::Offer && view.offer_id.as_deref() == Some(offer_id)
        });
        let decisions = control
            .receive
            .as_mut()
            .filter(|_| showing)
            .and_then(|s| s.decisions.take())
            .ok_or("Nothing is waiting for an answer")?;
        decisions
            .send(accept)
            .map_err(|_| "The transfer already ended".to_string())
    }

    pub(crate) fn start_browsing(&self) -> Result<Status, String> {
        let mut control = self.control.lock().unwrap();
        if control.receive.as_ref().is_some_and(|s| !s.finished()) {
            return Err("Stop receiving before sending".into());
        }
        control.browser = None;
        self.shared.peers.lock().unwrap().clear();
        let shared = self.shared.clone();
        let errors = self.shared.clone();
        let browser = discovery::browse(
            Arc::new(move |peers: Vec<discovery::Peer>| {
                let views = peers
                    .iter()
                    .map(|p| PeerView {
                        id: p.id.clone(),
                        label: p.label.clone(),
                    })
                    .collect();
                *shared.peers.lock().unwrap() = peers;
                shared.update(|status| status.peers = views);
            }),
            Arc::new(move |message| errors.update(|status| status.browse_error = Some(message))),
        )?;
        control.browser = Some(browser);
        self.shared.update(|status| {
            status.browsing = true;
            status.peers.clear();
            status.browse_error = None;
        });
        Ok(self.status())
    }

    pub(crate) fn stop_browsing(&self) {
        self.control.lock().unwrap().browser = None;
        self.shared.peers.lock().unwrap().clear();
        self.shared.update(|status| {
            status.browsing = false;
            status.peers.clear();
        });
    }

    /// Sends to a device the current search found. A search stopped by
    /// closing the sheet or leaving the foreground cannot be used any more.
    pub(crate) fn send(&self, peer_id: &str, code: &str, job: SendJob) -> Result<Status, String> {
        self.start_send(code, job, |control, shared| {
            if control.browser.is_none() {
                return Err("Look for the receiving device again.".into());
            }
            shared
                .peers
                .lock()
                .unwrap()
                .iter()
                .find(|p| p.id == peer_id)
                .cloned()
                .ok_or_else(|| "That device is no longer receiving".into())
        })
    }

    #[cfg(test)]
    fn send_to(&self, peer: discovery::Peer, code: &str, job: SendJob) -> Result<Status, String> {
        self.start_send(code, job, |_, _| Ok(peer))
    }

    fn start_send(
        &self,
        code: &str,
        job: SendJob,
        peer: impl FnOnce(&Control, &Shared) -> Result<discovery::Peer, String>,
    ) -> Result<Status, String> {
        let code: Zeroizing<String> =
            Zeroizing::new(code.chars().filter(|c| !c.is_whitespace()).collect());
        if !protocol::valid_code(&code) {
            return Err("Enter the 6-digit code shown on the other device".into());
        }
        if job.selection.as_ref().is_some_and(|paths| paths.is_empty()) {
            return Err("Select notes to send".into());
        }
        if self
            .control
            .lock()
            .unwrap()
            .receive
            .as_ref()
            .is_some_and(|s| !s.finished() && !s.cancel.cancelled())
        {
            return Err("Stop receiving before sending".into());
        }
        let mut control = self.idle_control()?;
        let peer = peer(&control, &self.shared)?;
        let session = session_bytes(&peer.id).ok_or("Invalid receiver")?;
        self.shared.update(|status| {
            status.send = Some(SendView {
                phase: Phase::Preparing,
                peer: peer.label.clone(),
                done: 0,
                total: 0,
                error: None,
            });
        });
        let cancel = Arc::new(Cancel::default());
        let shared = self.shared.clone();
        let flag = cancel.clone();
        let thread = std::thread::spawn(move || {
            let result = send(&shared, &flag, &job, &peer, &session, &code);
            flag.detach();
            shared.send(|view| match result {
                Ok(()) => view.phase = Phase::Done,
                Err(_) if flag.cancelled() => {
                    view.phase = Phase::Cancelled;
                    view.error = Some(cancelled());
                }
                Err(failure) => {
                    view.phase = Phase::Failed;
                    view.error = Some(failure);
                }
            });
        });
        control.send = Some(Session {
            cancel,
            decisions: None,
            thread: Some(thread),
            #[cfg(test)]
            peer: None,
        });
        Ok(self.status())
    }

    pub(crate) fn cancel_send(&self) {
        if let Some(session) = self.control.lock().unwrap().send.as_mut() {
            session.stop();
        }
    }

    /// Stops listening, browsing and sending, as when the app leaves the
    /// foreground. A received archive stays for its preview.
    pub(crate) fn stop_all(&self) {
        let mut control = self.control.lock().unwrap();
        let Control {
            receive,
            send,
            browser,
            ..
        } = &mut *control;
        for session in [receive, send].into_iter().flatten() {
            session.stop();
        }
        *browser = None;
        self.shared.peers.lock().unwrap().clear();
        drop(control);
        self.shared.update(|status| {
            status.browsing = false;
            status.peers.clear();
        });
    }

    pub(crate) fn received_path(&self) -> Option<PathBuf> {
        self.shared
            .received
            .lock()
            .unwrap()
            .as_ref()
            .map(|archive| archive.file.clone())
    }

    pub(crate) fn discard_received(&self) {
        *self.shared.received.lock().unwrap() = None;
        self.shared.update(|status| status.received = None);
    }

    #[cfg(test)]
    fn receiver_peer(&self) -> discovery::Peer {
        self.control
            .lock()
            .unwrap()
            .receive
            .as_ref()
            .and_then(|s| s.peer.clone())
            .unwrap()
    }
}

struct ReceiverCtx {
    shared: Arc<Shared>,
    cancel: Arc<Cancel>,
    decisions: mpsc::Receiver<bool>,
    cache: PathBuf,
}

const SENDING_DEVICE: &str = "The sending device";
const RECEIVING_DEVICE: &str = "The receiving device";

/// The paired stream, its channel, and the deadline its offer must meet.
fn accept_sender(
    ctx: &ReceiverCtx,
    listener: &TcpListener,
    session: &[u8; SESSION_LEN],
    code: &str,
) -> Result<(TcpStream, Channel, Instant), Failure> {
    let mut attempts_left = MAX_ATTEMPTS;
    loop {
        if ctx.cancel.cancelled() {
            return Err(cancelled());
        }
        let stream = match listener.accept() {
            Ok((stream, peer))
                if stream.local_addr().is_ok_and(|local| {
                    lan::Lan::current().link(local.ip(), peer.ip()).is_some()
                }) =>
            {
                stream
            }
            Ok(_) => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => {
                return Err(Failure::new(
                    FailureKind::Network,
                    format!("Stopped listening: {e}"),
                ))
            }
        };
        if prepare_stream(&stream, HANDSHAKE_TIMEOUT).is_err() {
            continue;
        }
        ctx.cancel.attach(&stream);
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        let mut timed = Timed::until(&stream, deadline);
        let failure =
            match protocol::receiver_handshake(&mut timed, code, session, attempts_left - 1) {
                Ok(channel) => return Ok((stream, channel, deadline)),
                Err(failure) => failure,
            };
        ctx.cancel.detach();
        match failure {
            failure if failure.counted => {
                log::info!("Wi-Fi transfer guess failed: {:?}", failure.error);
                attempts_left -= 1;
                ctx.shared
                    .receive(|view| view.attempts_left = attempts_left);
                if attempts_left == 0 {
                    return Err(Failure::new(
                        FailureKind::TooManyAttempts,
                        "Too many wrong codes. Start receiving again for a new code.",
                    ));
                }
            }
            failure => log::info!("Wi-Fi transfer handshake ended: {:?}", failure.error),
        }
    }
}

/// `message` without the parts that could name a place on this device, since
/// status reaches the screen without the redaction IPC errors get. Messages
/// chain their causes with ": ", and a link is kept only if, apart from a
/// quoted Forge-relative path such as `'notes/a.md'`, it holds no `/`, `\`,
/// `~` or `:`. Any other path, whatever its form, leaves the fixed message.
fn path_free(message: &str) -> String {
    let forge_relative = |path: &str| {
        ["daily/", "weekly/", "notes/", "templates/", "images/"]
            .iter()
            .any(|tree| path.starts_with(tree))
            && !path.contains(['\\', ':', '~'])
            && !path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
    };
    let public = |link: &&str| {
        let rest: String = link
            .split('\'')
            .enumerate()
            .filter(|(i, piece)| i % 2 == 0 || !forge_relative(piece))
            .map(|(_, piece)| piece)
            .collect();
        !rest.contains(['/', '\\', '~', ':'])
    };
    let kept: Vec<&str> = message.split(": ").filter(public).collect();
    if kept.is_empty() {
        "Couldn’t prepare the notes to send.".into()
    } else {
        kept.join(": ")
    }
}

fn read_offer(data: &[u8]) -> Result<Offer, Failure> {
    let invalid = || Failure::new(FailureKind::Invalid, "The sender’s offer was not valid.");
    if data.len() > MAX_OFFER {
        return Err(invalid());
    }
    let mut offer: Offer = serde_json::from_slice(data).map_err(|_| invalid())?;
    offer.sender = clean_label(&offer.sender);
    let name: String = offer.name.chars().take(56).collect();
    offer.name = crate::validation::sanitize_path_segment(&name, "Received");
    if offer.size == 0 {
        return Err(invalid());
    }
    if offer.size > MAX_ARCHIVE_FILE_BYTES {
        return Err(Failure::new(
            FailureKind::TooLarge,
            "This transfer is larger than Moldavite can import.",
        ));
    }
    Ok(offer)
}

fn await_decision(
    ctx: &ReceiverCtx,
    stream: &TcpStream,
    channel: &mut Channel,
) -> Result<bool, Failure> {
    let started = Instant::now();
    loop {
        match ctx.decisions.recv_timeout(Duration::from_millis(200)) {
            Ok(accept) => return Ok(accept),
            Err(RecvTimeoutError::Disconnected) => return Err(cancelled()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if ctx.cancel.cancelled() {
            return Err(cancelled());
        }
        if started.elapsed() > DECISION_TIMEOUT {
            return Err(Failure::new(
                FailureKind::Timeout,
                "The transfer waited too long for an answer. Ask the sender to try again.",
            ));
        }
        let gone = || wire_failure(ProtoError::Closed, SENDING_DEVICE);
        stream.set_nonblocking(true).map_err(|_| gone())?;
        let peeked = stream.peek(&mut [0]);
        stream.set_nonblocking(false).map_err(|_| gone())?;
        match peeked {
            Ok(0) => return Err(gone()),
            Ok(_) => {
                return Err(
                    match channel.recv(&mut Timed::within(stream, FRAME_GRACE), 0) {
                        Ok((Kind::Cancel, _)) => gone(),
                        Ok(_) => wire_failure(ProtoError::Unexpected, SENDING_DEVICE),
                        Err(error) => wire_failure(error, SENDING_DEVICE),
                    },
                )
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(_) => return Err(gone()),
        }
    }
}

fn receive(
    ctx: &ReceiverCtx,
    listener: TcpListener,
    advertisement: Option<Box<dyn Send>>,
    session: [u8; SESSION_LEN],
    code: Zeroizing<String>,
) -> Result<(), Failure> {
    let accepted = accept_sender(ctx, &listener, &session, &code);
    drop(advertisement);
    drop(listener);
    drop(code);
    let (stream, mut channel, deadline) = accepted?;
    ctx.shared.receive(|view| view.code = None);
    let wire = |error| {
        if ctx.cancel.cancelled() {
            cancelled()
        } else {
            wire_failure(error, SENDING_DEVICE)
        }
    };
    let (kind, data) = channel
        .recv(&mut Timed::until(&stream, deadline), MAX_OFFER)
        .map_err(wire)?;
    if kind != Kind::Offer {
        return Err(wire(ProtoError::Unexpected));
    }
    let offer = match read_offer(&data) {
        Ok(offer) => offer,
        Err(failure) => {
            let _ = channel.send(&mut Timed::within(&stream, FRAME_GRACE), Kind::Decline, &[]);
            return Err(failure);
        }
    };
    ctx.shared.receive(|view| {
        view.phase = Phase::Offer;
        view.offer = Some(offer.clone());
        view.offer_id = Some(format!("{:032x}", rand::random::<u128>()));
    });
    if !await_decision(ctx, &stream, &mut channel)? {
        let _ = channel.send(&mut Timed::within(&stream, FRAME_GRACE), Kind::Decline, &[]);
        return Err(cancelled());
    }
    channel
        .send(&mut Timed::within(&stream, IDLE_TIMEOUT), Kind::Accept, &[])
        .map_err(wire)?;
    ctx.shared.receive(|view| view.phase = Phase::Transferring);
    let dir = WorkDir::create(&ctx.cache, "in")?;
    let path = dir.0.join(format!("{}.zip", offer.name));
    let disk = |e: std::io::Error| Failure::new(FailureKind::Disk, format!("Cannot save: {e}"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(disk)?;
    let mut done = 0u64;
    let mut reported = 0u64;
    loop {
        let (kind, data) = channel
            .recv(&mut Timed::within(&stream, IDLE_TIMEOUT), CHUNK)
            .map_err(wire)?;
        match kind {
            Kind::Chunk if !data.is_empty() => {
                done += data.len() as u64;
                if done > offer.size {
                    return Err(Failure::new(
                        FailureKind::Invalid,
                        "The sender sent more than it offered, so nothing was saved.",
                    ));
                }
                file.write_all(&data).map_err(disk)?;
                if done - reported >= PROGRESS_STEP {
                    reported = done;
                    ctx.shared.receive(|view| view.done = done);
                }
            }
            Kind::End => break,
            Kind::Cancel => return Err(wire(ProtoError::Closed)),
            _ => return Err(wire(ProtoError::Unexpected)),
        }
    }
    if done != offer.size {
        return Err(wire(ProtoError::Truncated));
    }
    file.sync_all().map_err(disk)?;
    drop(file);
    if let Err(reason) = export_import::check_received(&path, offer.selection, &offer.counts) {
        log::warn!("Wi-Fi transfer refused what arrived: {reason}");
        let _ = channel.send(&mut Timed::within(&stream, FRAME_GRACE), Kind::Cancel, &[]);
        return Err(Failure::new(
            FailureKind::Invalid,
            "What arrived doesn’t match what was offered, so nothing was kept.",
        ));
    }
    let _ = channel.send(
        &mut Timed::within(&stream, FRAME_GRACE),
        Kind::Received,
        &[],
    );
    *ctx.shared.received.lock().unwrap() = Some(ReceivedArchive { dir, file: path });
    ctx.shared.update(|status| {
        status.received = Some(offer);
        if let Some(view) = status.receive.as_mut() {
            view.done = done;
        }
    });
    Ok(())
}

/// Connects only to addresses discovery found on the local link. The host
/// name is never looked up, so no query for it leaves through ordinary DNS.
fn connect(peer: &discovery::Peer, cancel: &Cancel) -> Result<TcpStream, Failure> {
    connect_with(
        peer,
        cancel,
        &lan::Lan::current(),
        Instant::now() + CONNECT_TIMEOUT,
        TcpStream::connect_timeout,
    )
}

/// Tries each address in turn within one `deadline`, and gives up as soon as
/// the send is cancelled, even with a connection just made. An address must
/// still be on the subnet of the interface it was found on, and the socket
/// must leave through that interface.
fn connect_with(
    peer: &discovery::Peer,
    cancel: &Cancel,
    lan: &lan::Lan,
    deadline: Instant,
    mut attempt: impl FnMut(&SocketAddr, Duration) -> std::io::Result<TcpStream>,
) -> Result<TcpStream, Failure> {
    let unreachable = Failure::new(
        FailureKind::Gone,
        format!(
            "Couldn’t reach {}. Check that both devices are on the same Wi-Fi network.",
            peer.label
        ),
    );
    let local: Vec<&(SocketAddr, u32)> = peer
        .addrs
        .iter()
        .filter(|(addr, interface)| lan.on_interface(addr.ip(), *interface))
        .collect();
    for (addr, interface) in local
        .iter()
        .filter(|(a, _)| a.is_ipv4())
        .chain(local.iter().filter(|(a, _)| a.is_ipv6()))
    {
        if cancel.cancelled() {
            return Err(cancelled());
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            break;
        }
        if let Ok(stream) = attempt(addr, wait) {
            if cancel.cancelled() {
                return Err(cancelled());
            }
            let local = stream.local_addr().map(|a| a.ip());
            if local.is_ok_and(|local| lan.link(local, addr.ip()) == Some(*interface)) {
                return Ok(stream);
            }
        }
    }
    if cancel.cancelled() {
        return Err(cancelled());
    }
    Err(unreachable)
}

fn send(
    shared: &Shared,
    cancel: &Cancel,
    job: &SendJob,
    peer: &discovery::Peer,
    session: &[u8; SESSION_LEN],
    code: &str,
) -> Result<(), Failure> {
    let dir = WorkDir::create(&job.cache, "out")?;
    let path = dir.0.join("transfer.zip");
    let counts = export_import::write_transfer_archive(
        &job.notes,
        &path,
        job.selection.as_deref(),
        &job.pin,
    )
    .map_err(|e| {
        log::warn!("Wi-Fi transfer export failed: {e}");
        Failure::new(FailureKind::Invalid, path_free(&e))
    })?;
    let size = std::fs::metadata(&path)
        .map_err(|e| Failure::new(FailureKind::Disk, e.to_string()))?
        .len();
    if size > MAX_ARCHIVE_FILE_BYTES {
        return Err(Failure::new(
            FailureKind::TooLarge,
            "This Forge is larger than Moldavite can transfer.",
        ));
    }
    if cancel.cancelled() {
        return Err(cancelled());
    }
    let random: [u8; 4] = rand::random();
    let offer = Offer {
        sender: device_label(&job.device, &random),
        name: if job.selection.is_some() {
            "Selected notes".into()
        } else {
            job.notes
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Forge".into())
        },
        selection: job.selection.is_some(),
        counts,
        size,
    };
    shared.send(|view| {
        view.phase = Phase::Connecting;
        view.total = size;
    });
    let stream = connect(peer, cancel)?;
    let network = |e: std::io::Error| Failure::new(FailureKind::Network, e.to_string());
    prepare_stream(&stream, HANDSHAKE_TIMEOUT).map_err(network)?;
    cancel.attach(&stream);
    let wire = |error| {
        if cancel.cancelled() {
            cancelled()
        } else {
            wire_failure(error, RECEIVING_DEVICE)
        }
    };
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let mut channel =
        protocol::sender_handshake(&mut Timed::until(&stream, deadline), code, session)
            .map_err(wire)?;
    shared.send(|view| view.phase = Phase::Waiting);
    let json = serde_json::to_vec(&offer)
        .map_err(|e| Failure::new(FailureKind::Invalid, e.to_string()))?;
    channel
        .send(&mut Timed::until(&stream, deadline), Kind::Offer, &json)
        .map_err(wire)?;
    let mut answer = Timed::within(&stream, DECISION_TIMEOUT + HANDSHAKE_TIMEOUT);
    match channel.recv(&mut answer, 0).map_err(wire)?.0 {
        Kind::Accept => {}
        Kind::Decline => {
            return Err(Failure::new(
                FailureKind::Declined,
                format!("{} declined the transfer.", peer.label),
            ))
        }
        _ => return Err(wire(ProtoError::Unexpected)),
    }
    shared.send(|view| view.phase = Phase::Transferring);
    let mut file =
        std::fs::File::open(&path).map_err(|e| Failure::new(FailureKind::Disk, e.to_string()))?;
    let mut buffer = Zeroizing::new(vec![0; CHUNK]);
    let mut done = 0u64;
    let mut reported = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| Failure::new(FailureKind::Disk, e.to_string()))?;
        if read == 0 {
            break;
        }
        channel
            .send(
                &mut Timed::within(&stream, IDLE_TIMEOUT),
                Kind::Chunk,
                &buffer[..read],
            )
            .map_err(wire)?;
        done += read as u64;
        if done - reported >= PROGRESS_STEP || done == size {
            reported = done;
            shared.send(|view| view.done = done);
        }
    }
    if done != size {
        let _ = channel.send(&mut Timed::within(&stream, FRAME_GRACE), Kind::Cancel, &[]);
        return Err(Failure::new(
            FailureKind::Invalid,
            "The Forge changed while sending. Try again.",
        ));
    }
    channel
        .send(&mut Timed::within(&stream, IDLE_TIMEOUT), Kind::End, &[])
        .map_err(wire)?;
    match channel
        .recv(&mut Timed::within(&stream, ACK_TIMEOUT), 0)
        .map_err(wire)?
        .0
    {
        Kind::Received => Ok(()),
        Kind::Cancel => Err(Failure::new(
            FailureKind::Invalid,
            format!("{} refused what was sent.", peer.label),
        )),
        _ => Err(wire(ProtoError::Unexpected)),
    }
}

/// The main window going away, or iOS taking the app out of the foreground,
/// ends every session even if the webview never reports being hidden.
pub(crate) fn stops_transfers(event: &tauri::WindowEvent) -> bool {
    match event {
        tauri::WindowEvent::Destroyed => true,
        #[cfg(mobile)]
        tauri::WindowEvent::Suspended => true,
        _ => false,
    }
}

fn cache_dir<R: tauri::Runtime>(webview: &tauri::Webview<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    webview.path().app_cache_dir().map_err(|e| e.to_string())
}

fn main_only<R: tauri::Runtime>(webview: &tauri::Webview<R>) -> Result<(), String> {
    if webview.label() == MAIN {
        Ok(())
    } else {
        Err("Wi-Fi transfer is only available in the main window".into())
    }
}

/// Status goes only through channels the main webview opened. An app event
/// would also reach a `listen()` for any target in every other webview.
#[derive(Clone, Default)]
pub(crate) struct Watchers(Arc<Mutex<Vec<tauri::ipc::Channel<Status>>>>);

impl Watchers {
    /// A page opens one channel and passes it again on each watch, so a
    /// known channel is not added twice.
    fn add(&self, channel: tauri::ipc::Channel<Status>) {
        let mut channels = self.0.lock().unwrap();
        channels.retain(|known| known.id() != channel.id());
        channels.push(channel);
        let extra = channels.len().saturating_sub(MAX_WATCHERS);
        channels.drain(..extra);
    }

    pub(crate) fn notifier(&self) -> Notify {
        let watchers = self.clone();
        Box::new(move |status| {
            for channel in watchers.0.lock().unwrap().iter() {
                let _ = channel.send(status.clone());
            }
        })
    }
}

/// Opens a status channel for the main webview and returns the status now.
/// The channel is built from its id only once the caller is the main webview,
/// since building it registers it for the life of the app on mobile.
#[tauri::command]
pub(crate) fn wifi_watch<R: tauri::Runtime>(
    updates: tauri::ipc::JavaScriptChannelId,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
    watchers: tauri::State<'_, Watchers>,
) -> Result<Status, String> {
    main_only(&webview)?;
    watchers.add(updates.channel_on(webview));
    Ok(state.status())
}

#[tauri::command]
pub(crate) fn wifi_receive_start<R: tauri::Runtime>(
    device: String,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<Status, String> {
    main_only(&webview)?;
    state.start_receiving(&device, cache_dir(&webview)?, true)
}

#[tauri::command]
pub(crate) fn wifi_receive_stop<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<(), String> {
    main_only(&webview)?;
    state.stop_receiving();
    Ok(())
}

#[tauri::command]
pub(crate) fn wifi_receive_decide<R: tauri::Runtime>(
    offer: String,
    accept: bool,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<(), String> {
    main_only(&webview)?;
    state.decide(&offer, accept)
}

#[tauri::command]
pub(crate) fn wifi_browse_start<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<Status, String> {
    main_only(&webview)?;
    state.start_browsing()
}

#[tauri::command]
pub(crate) fn wifi_browse_stop<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<(), String> {
    main_only(&webview)?;
    state.stop_browsing();
    Ok(())
}

#[tauri::command]
pub(crate) fn wifi_send<R: tauri::Runtime>(
    peer: String,
    code: String,
    paths: Option<Vec<String>>,
    device: String,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<Status, String> {
    main_only(&webview)?;
    let code = Zeroizing::new(code);
    let (notes, pin) = crate::paths::get_notes_dir_for_job()?;
    state.send(
        &peer,
        &code,
        SendJob {
            notes,
            cache: cache_dir(&webview)?,
            selection: paths,
            device,
            pin,
        },
    )
}

#[tauri::command]
pub(crate) fn wifi_send_cancel<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<(), String> {
    main_only(&webview)?;
    state.cancel_send();
    Ok(())
}

#[tauri::command]
pub(crate) fn wifi_stop_all<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<(), String> {
    main_only(&webview)?;
    state.stop_all();
    Ok(())
}

#[tauri::command]
pub(crate) async fn wifi_import_received(
    transfer: Transfer,
    webview: tauri::Webview,
    recent: tauri::State<'_, Arc<crate::forge_watcher::RecentWrites>>,
    index: tauri::State<'_, Arc<crate::backlinks_index::BacklinksIndex>>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<Outcome, String> {
    main_only(&webview)?;
    let path = state
        .received_path()
        .ok_or("The received notes are no longer available. Receive them again.")?;
    use tauri::Manager;
    let app = webview.app_handle();
    let outcome = export_import::import_received(path, transfer, app, &recent, &index).await?;
    if matches!(outcome, Outcome::Imported { .. }) {
        state.discard_received();
    }
    Ok(outcome)
}

#[tauri::command]
pub(crate) fn wifi_discard_received<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, WifiTransfer>,
) -> Result<(), String> {
    main_only(&webview)?;
    state.discard_received();
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
