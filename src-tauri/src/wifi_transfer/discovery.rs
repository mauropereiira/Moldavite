//! Finding receivers on the local network over DNS-SD (`_moldavite._tcp`).
//!
//! macOS and iOS call the system Bonjour daemon through `dns_sd` in libSystem,
//! which is what iOS allows without the multicast entitlement and what triggers
//! its Local Network prompt. Windows and Linux have no such daemon to rely on,
//! so they speak mDNS themselves through `mdns-sd`. Both publish the same TXT
//! keys: `v`, `id` (the random session id, also the instance name) and `label`
//! (the device label the receiver shows). Nothing else about the device goes out.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// Advertisements are unauthenticated, so the devices a crowded or hostile
/// network can list are bounded.
pub(crate) const MAX_PEERS: usize = 32;
pub(crate) const MAX_ADDRS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Peer {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    /// Each address with the interface it was found on.
    pub(crate) addrs: Vec<(SocketAddr, u32)>,
}

pub(crate) type OnPeers = Arc<dyn Fn(Vec<Peer>) + Send + Sync>;
pub(crate) type OnError = Arc<dyn Fn(String) + Send + Sync>;

pub(crate) fn txt(id: &str, label: &str) -> [(&'static str, String); 3] {
    [
        ("v", "1".to_string()),
        ("id", id.to_string()),
        ("label", label.to_string()),
    ]
}

/// A browsed instance becomes a peer only if its TXT names the same session id
/// as its instance name and speaks this version.
pub(crate) fn peer_from(
    instance: &str,
    lookup: impl Fn(&str) -> Option<String>,
    host: String,
    port: u16,
    addrs: Vec<(SocketAddr, u32)>,
) -> Option<Peer> {
    let id = lookup("id")?;
    if lookup("v").as_deref() != Some("1") || id != instance || !super::valid_session_hex(&id) {
        return None;
    }
    Some(Peer {
        label: super::clean_label(&lookup("label").unwrap_or_default()),
        id,
        host,
        port,
        addrs,
    })
}

/// The addresses a peer can be reached at: each on the subnet of the
/// interface it was found on, at most [`MAX_ADDRS`].
#[cfg_attr(any(target_os = "macos", target_os = "ios"), allow(dead_code))]
pub(crate) fn routes(
    found: impl IntoIterator<Item = (IpAddr, u32)>,
    port: u16,
    lan: &super::lan::Lan,
) -> Vec<(SocketAddr, u32)> {
    let mut routes: Vec<(SocketAddr, u32)> = Vec::new();
    for (ip, interface) in found {
        let route = (SocketAddr::new(ip, port), interface);
        if routes.len() < MAX_ADDRS && lan.on_interface(ip, interface) && !routes.contains(&route) {
            routes.push(route);
        }
    }
    routes
}

/// Adds or updates `peer`, turning away new devices once [`MAX_PEERS`] are
/// listed. Returns whether the list changed.
pub(crate) fn admit(peers: &mut std::collections::HashMap<String, Peer>, peer: Peer) -> bool {
    if !peers.contains_key(&peer.id) && peers.len() >= MAX_PEERS {
        return false;
    }
    peers.insert(peer.id.clone(), peer.clone()) != Some(peer)
}

pub(crate) const PERMISSION_DENIED: &str =
    "Moldavite can’t use the local network. Allow it in Settings → Privacy & Security → Local Network, then try again.";

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[path = "discovery_apple.rs"]
mod platform;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    all(test, target_os = "macos")
))]
#[path = "discovery_mdns.rs"]
pub(crate) mod mdns;

#[cfg(any(target_os = "windows", target_os = "linux"))]
use mdns as platform;

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    target_os = "linux"
)))]
mod platform {
    use super::*;
    pub(crate) struct Advertisement;
    pub(crate) struct Browser;
    pub(crate) fn advertise(_: &str, _: &str, _: u16, _: OnError) -> Result<Advertisement, String> {
        Err("Wi-Fi transfer isn’t available on this device".into())
    }
    pub(crate) fn browse(_: OnPeers, _: OnError) -> Result<Browser, String> {
        Err("Wi-Fi transfer isn’t available on this device".into())
    }
}

pub(crate) use platform::{advertise, browse, Browser};

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    type Found = Arc<Mutex<Vec<Peer>>>;

    fn collector() -> (Found, OnPeers, OnError) {
        let found: Found = Arc::default();
        let sink = found.clone();
        (
            found,
            Arc::new(move |peers| *sink.lock().unwrap() = peers),
            Arc::new(|message| panic!("{message}")),
        )
    }

    fn wait_for(found: &Found, id: &str, present: bool) -> Option<Peer> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            let peer = found.lock().unwrap().iter().find(|p| p.id == id).cloned();
            if peer.is_some() == present {
                return peer;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{id} present={present} not observed")
    }

    fn id() -> String {
        format!("{:032x}", rand::random::<u128>())
    }

    #[test]
    fn bonjour_advertisement_is_found_by_bonjour_and_by_mdns_sd() {
        let id = id();
        let advert = advertise(&id, "Mac TEST", 45_871, Arc::new(|m| panic!("{m}"))).unwrap();
        let (found, peers, errors) = collector();
        let _bonjour = browse(peers, errors).unwrap();
        let peer = wait_for(&found, &id, true).unwrap();
        assert_eq!((peer.label.as_str(), peer.port), ("Mac TEST", 45_871));
        assert_eq!(peer.host.to_ascii_lowercase(), format!("{id}.local."));
        let (other, peers, errors) = collector();
        let _mdns = mdns::browse(peers, errors).unwrap();
        let peer = wait_for(&other, &id, true).unwrap();
        assert_eq!(peer.port, 45_871);
        assert!(!peer.addrs.is_empty());
        assert_eq!(peer.host.to_ascii_lowercase(), format!("{id}.local."));
        drop(advert);
        wait_for(&found, &id, false);
    }

    #[test]
    fn mdns_sd_advertisement_is_found_by_bonjour() {
        let id = id();
        let advert = mdns::advertise(&id, "Linux PC TEST", 45_872, Arc::new(|_| {})).unwrap();
        let (found, peers, errors) = collector();
        let _bonjour = browse(peers, errors).unwrap();
        let peer = wait_for(&found, &id, true).unwrap();
        assert_eq!(peer.label, "Linux PC TEST");
        assert_eq!(peer.host.trim_end_matches('.'), format!("{id}.local"));
        drop(advert);
        wait_for(&found, &id, false);
    }

    #[test]
    fn the_device_list_stops_growing_at_its_cap() {
        let peer = |i: usize| Peer {
            id: format!("{i:032x}"),
            label: "Mac TEST".into(),
            host: "h.local.".into(),
            port: 1,
            addrs: Vec::new(),
        };
        let mut peers = std::collections::HashMap::new();
        for i in 0..MAX_PEERS {
            assert!(admit(&mut peers, peer(i)));
        }
        assert!(!admit(&mut peers, peer(MAX_PEERS)));
        assert!(!admit(&mut peers, peer(0)));
        let mut moved = peer(0);
        moved.port = 2;
        assert!(admit(&mut peers, moved));
        assert_eq!(peers.len(), MAX_PEERS);
    }

    #[test]
    fn instances_whose_txt_does_not_match_are_ignored() {
        let lookup = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.to_string())
            }
        };
        const ID: &str = "0123456789abcdef0123456789abcdef";
        let host = || "h.local.".to_string();
        assert!(peer_from(ID, lookup(&[("v", "1"), ("id", ID)]), host(), 1, vec![]).is_some());
        assert!(peer_from(ID, lookup(&[("v", "2"), ("id", ID)]), host(), 1, vec![]).is_none());
        assert!(peer_from(
            "other",
            lookup(&[("v", "1"), ("id", ID)]),
            host(),
            1,
            vec![]
        )
        .is_none());
        assert!(peer_from("x", lookup(&[("v", "1"), ("id", "x")]), host(), 1, vec![]).is_none());
    }
}
