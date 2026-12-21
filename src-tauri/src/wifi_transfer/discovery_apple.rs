use super::super::lan::Lan;
use super::{OnError, OnPeers, Peer, MAX_ADDRS, MAX_PEERS, PERMISSION_DENIED};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const LAN_REFRESH: Duration = Duration::from_secs(2);
const SERVICE: &str = "_moldavite._tcp";
/// Instances tracked and resolutions in flight, bounded like the device list.
const MAX_SEEN: usize = 64;
const MAX_PENDING: usize = 8;
const MAX_WAITING: usize = 2 * MAX_SEEN;

type Ref = *mut c_void;
const SHARE_CONNECTION: u32 = 0x4000;
const UNIQUE: u32 = 0x20;
const TYPE_A: u16 = 1;
const CLASS_IN: u16 = 1;
const RECORD_TTL: u32 = 120;
const ADD: u32 = 0x2;
const MORE_COMING: u32 = 0x1;
const POLICY_DENIED: i32 = -65570;
const NO_NETWORK: &str =
    "Moldavite can’t find a local network to receive on. Connect to Wi-Fi and try again.";
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
const PROTOCOL_IPV4: u32 = 0x1;
const PROTOCOL_IPV6: u32 = 0x2;
/// Multicast DNS only: the default domains could include a unicast DNS
/// domain the network's resolver serves.
const DOMAIN: &CStr = c"local.";

type RecordReply = extern "C" fn(Ref, Ref, u32, i32, *mut c_void);
type RegisterReply =
    extern "C" fn(Ref, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type BrowseReply =
    extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type AddrReply =
    extern "C" fn(Ref, u32, u32, i32, *const c_char, *const libc::sockaddr, u32, *mut c_void);
type ResolveReply = extern "C" fn(
    Ref,
    u32,
    u32,
    i32,
    *const c_char,
    *const c_char,
    u16,
    u16,
    *const u8,
    *mut c_void,
);

extern "C" {
    fn DNSServiceCreateConnection(sd: *mut Ref) -> i32;
    fn DNSServiceRefSockFD(sd: Ref) -> c_int;
    fn DNSServiceProcessResult(sd: Ref) -> i32;
    fn DNSServiceRefDeallocate(sd: Ref);
    fn DNSServiceRegisterRecord(
        sd: Ref,
        record: *mut Ref,
        flags: u32,
        interface: u32,
        fullname: *const c_char,
        rrtype: u16,
        rrclass: u16,
        rdlen: u16,
        rdata: *const c_void,
        ttl: u32,
        callback: RecordReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRegister(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port: u16,
        txt_len: u16,
        txt: *const c_void,
        callback: RegisterReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceBrowse(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        regtype: *const c_char,
        domain: *const c_char,
        callback: BrowseReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceGetAddrInfo(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        protocol: u32,
        hostname: *const c_char,
        callback: AddrReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceResolve(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        callback: ResolveReply,
        context: *mut c_void,
    ) -> i32;
}

fn message(code: i32) -> String {
    if code == POLICY_DENIED {
        PERMISSION_DENIED.into()
    } else {
        format!("Bonjour isn’t available (error {code})")
    }
}

struct Owned(Ref);
// The reference is used only by the thread that owns it after the hand-off.
unsafe impl Send for Owned {}

/// Processes Bonjour replies for `main` on a background thread until dropped;
/// the callbacks run on that thread, one at a time.
struct Pump {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Pump {
    fn start<S: Send + 'static>(
        main: Ref,
        mut state: Box<S>,
        on_error: OnError,
        after: fn(&mut S, bool),
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let main = Owned(main);
        let thread = std::thread::spawn(move || {
            let main = main;
            let fd = unsafe { DNSServiceRefSockFD(main.0) };
            while !flag.load(Ordering::Acquire) {
                let mut poll = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut poll, 1, 250) };
                if ready == 0 {
                    after(&mut state, true);
                } else if ready > 0 {
                    let err = unsafe { DNSServiceProcessResult(main.0) };
                    after(&mut state, false);
                    if err != 0 {
                        on_error(message(err));
                        break;
                    }
                } else if ready < 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                {
                    on_error("Bonjour stopped responding".into());
                    break;
                }
            }
            unsafe { DNSServiceRefDeallocate(main.0) };
            drop(state);
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn encode_txt(id: &str, label: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for (key, value) in super::txt(id, label) {
        let pair = format!("{key}={value}");
        out.push(u8::try_from(pair.len()).map_err(|_| "Device label too long")?);
        out.extend(pair.as_bytes());
    }
    Ok(out)
}

fn decode_txt(txt: &[u8]) -> HashMap<String, String> {
    let mut pairs = HashMap::new();
    let mut rest = txt;
    while let Some((&len, tail)) = rest.split_first() {
        let Some(entry) = tail.get(..usize::from(len)) else {
            break;
        };
        if let Some((key, value)) = String::from_utf8_lossy(entry).split_once('=') {
            pairs
                .entry(key.to_ascii_lowercase())
                .or_insert_with(|| value.to_string());
        }
        rest = &tail[usize::from(len)..];
    }
    pairs
}

pub(crate) struct Advertisement(#[allow(dead_code)] Pump);

extern "C" fn registered(
    _: Ref,
    _: u32,
    err: i32,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    context: *mut c_void,
) {
    if err != 0 {
        let on_error = unsafe { &*(context as *const OnError) };
        on_error(message(err));
    }
}

extern "C" fn recorded(_: Ref, _: Ref, _: u32, err: i32, context: *mut c_void) {
    if err != 0 {
        let on_error = unsafe { &*(context as *const OnError) };
        on_error(message(err));
    }
}

/// Publishes `<id>.local.` with this device's address on each local network
/// interface, so the service can name a host that says nothing about who owns
/// the device. Returns the host, or `None` when there is no address to
/// publish or Bonjour turns the records down. Advertising then fails: with no
/// host Bonjour would fall back to the computer's own name.
fn session_host(
    main: Ref,
    id: &str,
    context: *mut c_void,
    addrs: &[(u32, Ipv4Addr)],
) -> Option<CString> {
    let host = CString::new(format!("{id}.local.")).ok()?;
    if addrs.iter().all(|(_, ip)| ip.is_loopback()) {
        return None;
    }
    for &(interface, ip) in addrs {
        let mut record: Ref = std::ptr::null_mut();
        let rdata = ip.octets();
        let err = unsafe {
            DNSServiceRegisterRecord(
                main,
                &mut record,
                UNIQUE,
                interface,
                host.as_ptr(),
                TYPE_A,
                CLASS_IN,
                rdata.len() as u16,
                rdata.as_ptr().cast(),
                RECORD_TTL,
                recorded,
                context,
            )
        };
        if err != 0 {
            return None;
        }
    }
    Some(host)
}

pub(crate) fn advertise(
    id: &str,
    label: &str,
    port: u16,
    on_error: OnError,
) -> Result<Advertisement, String> {
    advertise_on(id, label, port, on_error, &Lan::current().own_ipv4())
}

fn advertise_on(
    id: &str,
    label: &str,
    port: u16,
    on_error: OnError,
    addrs: &[(u32, Ipv4Addr)],
) -> Result<Advertisement, String> {
    let txt = encode_txt(id, label)?;
    let name = CString::new(id).map_err(|e| e.to_string())?;
    let regtype = CString::new(SERVICE).unwrap();
    let context = Box::new(on_error.clone());
    let context_ptr = &*context as *const OnError as *mut c_void;
    let mut main: Ref = std::ptr::null_mut();
    let err = unsafe { DNSServiceCreateConnection(&mut main) };
    if err != 0 {
        return Err(message(err));
    }
    let Some(host) = session_host(main, id, context_ptr, addrs) else {
        unsafe { DNSServiceRefDeallocate(main) };
        return Err(NO_NETWORK.into());
    };
    let mut sd = main;
    let err = unsafe {
        DNSServiceRegister(
            &mut sd,
            SHARE_CONNECTION,
            0,
            name.as_ptr(),
            regtype.as_ptr(),
            DOMAIN.as_ptr(),
            host.as_ptr(),
            port.to_be(),
            txt.len() as u16,
            txt.as_ptr().cast(),
            registered,
            context_ptr,
        )
    };
    if err != 0 {
        unsafe { DNSServiceRefDeallocate(main) };
        return Err(message(err));
    }
    Ok(Advertisement(Pump::start(
        main,
        context,
        on_error,
        |_, _| {},
    )))
}

struct BrowseState {
    main: Ref,
    regtype: CString,
    seen: HashMap<String, HashSet<u32>>,
    waiting: VecDeque<(String, u32)>,
    resolving: HashMap<String, (Ref, Instant)>,
    addressing: HashMap<String, (Ref, Instant, Peer)>,
    /// The interface each instance was last looked up on: the cursor its
    /// retries rotate from.
    tried: HashMap<String, u32>,
    finished: Vec<Ref>,
    peers: HashMap<String, Peer>,
    lan: Lan,
    lan_at: Instant,
    changed: bool,
    more_coming: bool,
    on_peers: OnPeers,
    on_error: OnError,
}

// Only the pump thread touches the state once browsing has started.
unsafe impl Send for BrowseState {}

impl BrowseState {
    fn new(main: Ref, on_peers: OnPeers, on_error: OnError) -> Box<Self> {
        Box::new(Self {
            main,
            regtype: CString::new(SERVICE).unwrap(),
            seen: HashMap::new(),
            waiting: VecDeque::new(),
            resolving: HashMap::new(),
            addressing: HashMap::new(),
            tried: HashMap::new(),
            finished: Vec::new(),
            peers: HashMap::new(),
            lan: Lan::current(),
            lan_at: Instant::now(),
            changed: false,
            more_coming: false,
            on_peers,
            on_error,
        })
    }

    /// Runs after each batch of replies, and on idle ticks: frees finished
    /// and stuck resolutions, starts waiting ones, and publishes the list
    /// once Bonjour has nothing more queued.
    fn after(&mut self, idle: bool) {
        let now = Instant::now();
        if now.duration_since(self.lan_at) > LAN_REFRESH {
            self.lan = Lan::current();
            self.lan_at = now;
        }
        let late = |started: &Instant| now.duration_since(*started) > RESOLVE_TIMEOUT;
        let stuck: Vec<String> = self
            .resolving
            .iter()
            .filter(|(_, (_, started))| late(started))
            .map(|(instance, _)| instance.clone())
            .collect();
        for instance in stuck {
            if let Some((sd, _)) = self.resolving.remove(&instance) {
                self.finished.push(sd);
                self.retry(&instance);
            }
        }
        let answered: Vec<String> = self
            .addressing
            .iter()
            .filter(|(_, (_, started, _))| late(started))
            .map(|(instance, _)| instance.clone())
            .collect();
        for instance in answered {
            if let Some((sd, _, _)) = self.addressing.remove(&instance) {
                self.finished.push(sd);
                if !self.peers.contains_key(&instance) {
                    self.retry(&instance);
                }
            }
        }
        self.release_finished();
        self.resolve_waiting();
        if self.changed && (idle || !self.more_coming) {
            self.changed = false;
            (self.on_peers)(self.peers.values().cloned().collect());
        }
    }

    /// Queues a lookup, unless it is queued already or the queue is full.
    fn wait(&mut self, instance: String, interface: u32) {
        if self.waiting.len() < MAX_WAITING
            && !self
                .waiting
                .iter()
                .any(|(i, n)| *i == instance && *n == interface)
        {
            self.waiting.push_back((instance, interface));
        }
    }

    /// Queues `instance` again after a lookup that failed or didn't answer in
    /// time, on the next interface it was seen on after the one just tried,
    /// so every interface gets its turn.
    fn retry(&mut self, instance: &str) {
        let Some(seen) = self.seen.get(instance) else {
            return;
        };
        let mut interfaces: Vec<u32> = seen.iter().copied().collect();
        interfaces.sort_unstable();
        let last = self.tried.get(instance).copied();
        let next = interfaces
            .iter()
            .copied()
            .find(|interface| Some(*interface) > last)
            .or(interfaces.first().copied());
        if let Some(interface) = next {
            self.wait(instance.to_string(), interface);
        }
    }

    fn resolve_waiting(&mut self) {
        let context = self as *mut Self as *mut c_void;
        while self.resolving.len() + self.addressing.len() < MAX_PENDING
            && self.peers.len() < MAX_PEERS
        {
            let Some((instance, interface)) = self.waiting.pop_front() else {
                break;
            };
            if !self
                .seen
                .get(&instance)
                .is_some_and(|interfaces| interfaces.contains(&interface))
                || self.peers.contains_key(&instance)
                || self.resolving.contains_key(&instance)
                || self.addressing.contains_key(&instance)
            {
                continue;
            }
            let name = CString::new(instance.as_str()).unwrap();
            let mut sd = self.main;
            let err = unsafe {
                DNSServiceResolve(
                    &mut sd,
                    SHARE_CONNECTION,
                    interface,
                    name.as_ptr(),
                    self.regtype.as_ptr(),
                    DOMAIN.as_ptr(),
                    resolved,
                    context,
                )
            };
            if err == 0 {
                self.tried.insert(instance.clone(), interface);
                self.resolving.insert(instance, (sd, Instant::now()));
            }
        }
    }

    fn release_finished(&mut self) {
        for sd in self.finished.drain(..) {
            unsafe { DNSServiceRefDeallocate(sd) };
        }
    }
}

extern "C" fn browsed(
    _: Ref,
    flags: u32,
    interface: u32,
    err: i32,
    name: *const c_char,
    _: *const c_char,
    domain: *const c_char,
    context: *mut c_void,
) {
    let state = unsafe { &mut *(context as *mut BrowseState) };
    if err != 0 {
        (state.on_error)(message(err));
        return;
    }
    state.more_coming = flags & MORE_COMING != 0;
    if name.is_null() || domain.is_null() {
        return;
    }
    let instance = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    let local = unsafe { CStr::from_ptr(domain) }
        .to_bytes()
        .eq_ignore_ascii_case(DOMAIN.to_bytes());
    if !super::super::valid_session_hex(&instance) || !local {
        return;
    }
    if flags & ADD != 0 {
        if !state.lan.has_interface(interface)
            || (!state.seen.contains_key(&instance) && state.seen.len() >= MAX_SEEN)
        {
            return;
        }
        let interfaces = state.seen.entry(instance.clone()).or_default();
        if interfaces.insert(interface) {
            state.wait(instance, interface);
            state.resolve_waiting();
        }
        return;
    }
    let gone = state.seen.get_mut(&instance).is_none_or(|interfaces| {
        interfaces.remove(&interface);
        interfaces.is_empty()
    });
    state
        .waiting
        .retain(|(i, n)| *i != instance || (!gone && *n != interface));
    if gone {
        state.seen.remove(&instance);
        state.tried.remove(&instance);
        if let Some((sd, _)) = state.resolving.remove(&instance) {
            state.finished.push(sd);
        }
        if let Some((sd, _, _)) = state.addressing.remove(&instance) {
            state.finished.push(sd);
        }
        if state.peers.remove(&instance).is_some() {
            state.changed = true;
        }
    }
}

/// The result arguments, flags included, are undefined when `err` is set
/// (`dns_sd.h`), so a failure is matched to its lookup by `sd` and nothing
/// else is read.
extern "C" fn resolved(
    sd: Ref,
    flags: u32,
    interface: u32,
    err: i32,
    fullname: *const c_char,
    host: *const c_char,
    port: u16,
    txt_len: u16,
    txt: *const u8,
    context: *mut c_void,
) {
    let state = unsafe { &mut *(context as *mut BrowseState) };
    let Some(instance) = state
        .resolving
        .iter()
        .find(|(_, (r, _))| *r == sd)
        .map(|(instance, _)| instance.clone())
    else {
        return;
    };
    if let Some((sd, _)) = state.resolving.remove(&instance) {
        state.finished.push(sd);
    }
    if err != 0 || fullname.is_null() || host.is_null() {
        state.retry(&instance);
        return;
    }
    state.more_coming = flags & MORE_COMING != 0;
    if !state.seen.contains_key(&instance) {
        return;
    }
    let txt = if txt.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(txt, usize::from(txt_len)) }
    };
    let pairs = decode_txt(txt);
    let host_name = unsafe { CStr::from_ptr(host) };
    let on_link = host_name
        .to_str()
        .is_ok_and(|h| h.to_ascii_lowercase().ends_with(".local."));
    let Some(peer) = super::peer_from(
        &instance,
        |key| pairs.get(key).cloned(),
        host_name.to_string_lossy().into_owned(),
        u16::from_be(port),
        Vec::new(),
    ) else {
        return;
    };
    if !on_link || state.addressing.contains_key(&instance) {
        return;
    }
    let mut sd = state.main;
    let err = unsafe {
        DNSServiceGetAddrInfo(
            &mut sd,
            SHARE_CONNECTION,
            interface,
            PROTOCOL_IPV4 | PROTOCOL_IPV6,
            host,
            addressed,
            context,
        )
    };
    if err == 0 {
        state
            .addressing
            .insert(instance, (sd, Instant::now(), peer));
    }
}

unsafe fn socket_addr(
    address: *const libc::sockaddr,
    interface: u32,
    port: u16,
) -> Option<SocketAddr> {
    match i32::from((*address).sa_family) {
        libc::AF_INET => {
            let v4 = &*(address as *const libc::sockaddr_in);
            Some(SocketAddr::from((
                Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr)),
                port,
            )))
        }
        libc::AF_INET6 => {
            let v6 = &*(address as *const libc::sockaddr_in6);
            let scope = if v6.sin6_scope_id == 0 {
                interface
            } else {
                v6.sin6_scope_id
            };
            Some(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(v6.sin6_addr.s6_addr),
                port,
                0,
                scope,
            )))
        }
        _ => None,
    }
}

/// An address for a resolved host, looked up on the interface the service
/// was found on. Only an address on that interface's subnet makes the device
/// appear, and it keeps that interface for connecting.
extern "C" fn addressed(
    sd: Ref,
    flags: u32,
    interface: u32,
    err: i32,
    _: *const c_char,
    address: *const libc::sockaddr,
    _: u32,
    context: *mut c_void,
) {
    let state = unsafe { &mut *(context as *mut BrowseState) };
    if err != 0 || address.is_null() {
        return;
    }
    state.more_coming = flags & MORE_COMING != 0;
    if flags & ADD == 0 {
        return;
    }
    let Some((_, _, peer)) = state.addressing.values_mut().find(|(r, _, _)| *r == sd) else {
        return;
    };
    let Some(addr) = (unsafe { socket_addr(address, interface, peer.port) }) else {
        return;
    };
    let route = (addr, interface);
    if !state.lan.on_interface(addr.ip(), interface)
        || peer.addrs.contains(&route)
        || peer.addrs.len() >= MAX_ADDRS
    {
        return;
    }
    peer.addrs.push(route);
    let peer = peer.clone();
    state.changed |= super::admit(&mut state.peers, peer);
}

pub(crate) struct Browser(#[allow(dead_code)] Pump);

pub(crate) fn browse(on_peers: OnPeers, on_error: OnError) -> Result<Browser, String> {
    let mut main: Ref = std::ptr::null_mut();
    let err = unsafe { DNSServiceCreateConnection(&mut main) };
    if err != 0 {
        return Err(message(err));
    }
    let mut state = BrowseState::new(main, on_peers, on_error.clone());
    let mut sd = main;
    let context = &mut *state as *mut BrowseState as *mut c_void;
    let err = unsafe {
        DNSServiceBrowse(
            &mut sd,
            SHARE_CONNECTION,
            0,
            state.regtype.as_ptr(),
            DOMAIN.as_ptr(),
            browsed,
            context,
        )
    };
    if err != 0 {
        unsafe { DNSServiceRefDeallocate(main) };
        return Err(message(err));
    }
    Ok(Browser(Pump::start(
        main,
        state,
        on_error,
        BrowseState::after,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type Published = Arc<Mutex<Vec<usize>>>;

    fn state() -> (Box<BrowseState>, Published) {
        let mut main: Ref = std::ptr::null_mut();
        assert_eq!(unsafe { DNSServiceCreateConnection(&mut main) }, 0);
        let published: Published = Arc::default();
        let sink = published.clone();
        let state = BrowseState::new(
            main,
            Arc::new(move |peers: Vec<Peer>| sink.lock().unwrap().push(peers.len())),
            Arc::new(|_| {}),
        );
        (state, published)
    }

    fn add(state: &mut BrowseState, name: &str) {
        announce(state, name, 1, ADD | MORE_COMING);
    }

    fn announce(state: &mut BrowseState, name: &str, interface: u32, flags: u32) {
        let name = CString::new(name).unwrap();
        let domain = CString::new("local.").unwrap();
        browsed(
            std::ptr::null_mut(),
            flags,
            interface,
            0,
            name.as_ptr(),
            std::ptr::null(),
            domain.as_ptr(),
            state as *mut BrowseState as *mut c_void,
        );
    }

    fn resolve(state: &mut BrowseState, id: &str) {
        let fullname = CString::new(format!("{id}._moldavite._tcp.local.")).unwrap();
        let host = CString::new(format!("{id}.local.")).unwrap();
        let txt = encode_txt(id, "Mac TEST").unwrap();
        let sd = state
            .resolving
            .get(id)
            .map_or(std::ptr::null_mut(), |(sd, _)| *sd);
        resolved(
            sd,
            MORE_COMING,
            1,
            0,
            fullname.as_ptr(),
            host.as_ptr(),
            1234u16.to_be(),
            txt.len() as u16,
            txt.as_ptr(),
            state as *mut BrowseState as *mut c_void,
        );
    }

    fn resolve_to(state: &mut BrowseState, id: &str, host: &str) {
        let fullname = CString::new(format!("{id}._moldavite._tcp.local.")).unwrap();
        let host = CString::new(host).unwrap();
        let txt = encode_txt(id, "Mac TEST").unwrap();
        let sd = state
            .resolving
            .get(id)
            .map_or(std::ptr::null_mut(), |(sd, _)| *sd);
        resolved(
            sd,
            0,
            1,
            0,
            fullname.as_ptr(),
            host.as_ptr(),
            1234u16.to_be(),
            txt.len() as u16,
            txt.as_ptr(),
            state as *mut BrowseState as *mut c_void,
        );
    }

    #[test]
    fn a_service_whose_host_is_not_on_the_local_link_is_ignored() {
        let (mut state, _) = state();
        let id = format!("{:032x}", 7);
        add(&mut state, &id);
        resolve_to(&mut state, &id, "example.invalid.");
        BrowseState::after(&mut state, true);
        assert!(state.peers.is_empty());
    }

    #[test]
    fn a_peer_is_listed_only_once_an_on_link_address_answers() {
        let (mut state, published) = state();
        let id = format!("{:032x}", 8);
        add(&mut state, &id);
        resolve_to(&mut state, &id, &format!("{id}.local."));
        BrowseState::after(&mut state, true);
        assert!(state.peers.is_empty());
        assert!(published.lock().unwrap().is_empty());

        answer(&mut state, &id, 1, [198, 51, 100, 7]);
        BrowseState::after(&mut state, true);
        assert!(state.peers.is_empty());
        answer(&mut state, &id, 1, [127, 0, 0, 1]);
        BrowseState::after(&mut state, true);
        assert_eq!(
            state.peers[&id].addrs,
            vec![(SocketAddr::from(([127, 0, 0, 1], 1234)), 1)]
        );
        assert_eq!(*published.lock().unwrap(), vec![1]);
    }

    fn answer(state: &mut BrowseState, id: &str, interface: u32, ip: [u8; 4]) {
        let address = libc::sockaddr_in {
            sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
            sin_family: libc::AF_INET as u8,
            sin_port: 0,
            sin_addr: libc::in_addr {
                s_addr: u32::from_be_bytes(ip).to_be(),
            },
            sin_zero: [0; 8],
        };
        addressed(
            state.addressing[id].0,
            ADD,
            interface,
            0,
            std::ptr::null(),
            &address as *const libc::sockaddr_in as *const libc::sockaddr,
            0,
            state as *mut BrowseState as *mut c_void,
        );
    }

    #[test]
    fn an_address_counts_only_on_the_subnet_of_the_interface_it_answered_on() {
        let (mut state, _) = state();
        state.lan = Lan::of(&[
            ("lo0", 1, "127.0.0.1", "255.0.0.0", false),
            ("en0", 4, "192.168.10.5", "255.255.255.0", false),
            ("en1", 6, "10.0.0.5", "255.255.255.0", false),
        ]);
        state.lan_at = Instant::now();
        let id = format!("{:032x}", 11);
        add(&mut state, &id);
        resolve_to(&mut state, &id, &format!("{id}.local."));
        answer(&mut state, &id, 4, [10, 0, 0, 88]);
        answer(&mut state, &id, 4, [127, 0, 0, 1]);
        assert!(state.peers.is_empty());
        answer(&mut state, &id, 4, [192, 168, 10, 7]);
        assert_eq!(
            state.peers[&id].addrs,
            vec![(SocketAddr::from(([192, 168, 10, 7], 1234)), 4)]
        );
    }

    #[test]
    fn a_failed_resolution_is_not_read_and_is_retried() {
        let (mut state, published) = state();
        let id = format!("{:032x}", 9);
        add(&mut state, &id);
        let sd = state.resolving[&id].0;
        resolved(
            sd,
            0,
            1,
            -65537,
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
            std::ptr::null(),
            &mut *state as *mut BrowseState as *mut c_void,
        );
        assert!(!state.resolving.contains_key(&id));
        assert_eq!(state.finished, vec![sd]);
        assert!(state.waiting.iter().any(|(i, _)| *i == id));
        BrowseState::after(&mut state, true);
        assert!(state.resolving.contains_key(&id));
        assert!(published.lock().unwrap().is_empty());
    }

    #[test]
    fn a_failed_reply_leaves_more_coming_alone() {
        let (mut state, _) = state();
        let id = format!("{:032x}", 14);
        for (before, flags) in [(true, 0), (false, MORE_COMING)] {
            add(&mut state, &id);
            state.more_coming = before;
            let sd = state.resolving[&id].0;
            resolved(
                sd,
                flags,
                1,
                -65537,
                std::ptr::null(),
                std::ptr::null(),
                0,
                0,
                std::ptr::null(),
                &mut *state as *mut BrowseState as *mut c_void,
            );
            assert_eq!(state.more_coming, before);
            addressed(
                sd,
                flags | ADD,
                1,
                -65537,
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut *state as *mut BrowseState as *mut c_void,
            );
            assert_eq!(state.more_coming, before);
            BrowseState::after(&mut state, true);
            announce(&mut state, &id, 1, 0);
        }
    }

    #[test]
    fn retries_cycle_through_every_interface_the_instance_was_seen_on() {
        let (mut state, _) = state();
        let id = format!("{:032x}", 10);
        state.seen.insert(id.clone(), HashSet::from([1, 2, 3]));
        let mut order = Vec::new();
        for _ in 0..6 {
            state.retry(&id);
            let (instance, interface) = state.waiting.pop_front().unwrap();
            state.waiting.retain(|(i, _)| *i != instance);
            state.tried.insert(instance, interface);
            order.push(interface);
        }
        assert_eq!(order, vec![1, 2, 3, 1, 2, 3]);
    }

    #[test]
    fn a_flood_of_advertisements_is_capped_and_published_in_batches() {
        let (mut state, published) = state();
        for i in 0..512 {
            add(&mut state, &format!("not-a-session-{i}"));
        }
        assert!(state.seen.is_empty() && state.resolving.is_empty());

        let ids: Vec<String> = (0..512u128).map(|i| format!("{i:032x}")).collect();
        for id in &ids {
            add(&mut state, id);
        }
        assert!(state.seen.len() <= MAX_SEEN, "{}", state.seen.len());
        assert!(
            state.resolving.len() <= MAX_PENDING,
            "{}",
            state.resolving.len()
        );

        for id in &ids {
            resolve(&mut state, id);
        }
        assert!(state.peers.len() <= MAX_PEERS, "{}", state.peers.len());
        BrowseState::after(&mut state, true);
        let published = published.lock().unwrap().clone();
        assert!(published.len() <= 1, "{published:?}");
        assert!(
            published.iter().sum::<usize>() <= MAX_PEERS,
            "{published:?}"
        );
    }

    #[test]
    fn withdrawn_instances_leave_the_queue_and_the_queue_is_capped() {
        let (mut state, _) = state();
        state.lan = Lan::of(&[
            ("lo0", 1, "127.0.0.1", "255.0.0.0", false),
            ("en0", 4, "192.168.10.5", "255.255.255.0", false),
            ("en1", 6, "10.0.0.5", "255.255.255.0", false),
        ]);
        state.lan_at = Instant::now();
        for i in 0..MAX_PEERS {
            let id = format!("{:032x}", 1u128 << 64 | i as u128);
            state.peers.insert(
                id.clone(),
                Peer {
                    id,
                    label: "Mac TEST".into(),
                    host: "h.local.".into(),
                    port: 1,
                    addrs: Vec::new(),
                },
            );
        }
        for round in 0..16u128 {
            let ids: Vec<String> = (0..MAX_SEEN as u128)
                .map(|i| format!("{:032x}", round << 32 | i))
                .collect();
            for id in &ids {
                for interface in [1, 4, 6] {
                    announce(&mut state, id, interface, ADD | MORE_COMING);
                }
            }
            assert!(
                state.waiting.len() <= MAX_WAITING,
                "{}",
                state.waiting.len()
            );
            for id in &ids {
                announce(&mut state, id, 4, MORE_COMING);
            }
            assert!(state.waiting.iter().all(|(_, n)| *n != 4));
            for id in &ids {
                for interface in [1, 6] {
                    announce(&mut state, id, interface, MORE_COMING);
                }
            }
            assert!(state.waiting.is_empty(), "{}", state.waiting.len());
            assert!(state.seen.is_empty());
        }
    }

    #[test]
    fn a_lookup_starts_only_on_an_interface_the_instance_is_still_seen_on() {
        let (mut state, _) = state();
        let id = format!("{:032x}", 12);
        state.seen.insert(id.clone(), HashSet::from([1]));
        state.waiting.push_back((id.clone(), 7));
        state.resolve_waiting();
        assert!(state.resolving.is_empty());
    }

    #[test]
    fn advertising_with_no_local_address_fails_instead_of_naming_the_computer() {
        let id = format!("{:032x}", 13);
        for addrs in [&[][..], &[(1, Ipv4Addr::LOCALHOST)][..]] {
            assert!(advertise_on(&id, "Mac TEST", 45_873, Arc::new(|_| {}), addrs).is_err());
        }
    }

    #[test]
    fn txt_round_trips_and_tolerates_truncation() {
        let txt = encode_txt("ab", "Mac 7F3K").unwrap();
        let pairs = decode_txt(&txt);
        assert_eq!(pairs["v"], "1");
        assert_eq!(pairs["id"], "ab");
        assert_eq!(pairs["label"], "Mac 7F3K");
        assert_eq!(decode_txt(&txt[..txt.len() - 2]).get("label"), None);
        assert!(decode_txt(&[255, b'a']).is_empty());
    }
}
