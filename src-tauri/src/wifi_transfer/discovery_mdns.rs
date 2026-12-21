use super::{OnError, OnPeers, Peer};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

const TYPE: &str = "_moldavite._tcp.local.";

fn failed(error: mdns_sd::Error) -> String {
    format!("Local network discovery failed: {error}")
}

pub(crate) struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
        let _ = self.daemon.shutdown();
    }
}

/// The host name is the session id, so the records carry no computer name.
pub(crate) fn advertise(
    id: &str,
    label: &str,
    port: u16,
    _on_error: OnError,
) -> Result<Advertisement, String> {
    let daemon = ServiceDaemon::new().map_err(failed)?;
    let txt = super::txt(id, label);
    let properties: Vec<(&str, &str)> = txt.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let info = ServiceInfo::new(TYPE, id, &format!("{id}.local."), "", port, &properties[..])
        .map_err(failed)?
        .enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info).map_err(failed)?;
    Ok(Advertisement { daemon, fullname })
}

pub(crate) struct Browser {
    daemon: ServiceDaemon,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.daemon.stop_browse(TYPE);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = self.daemon.shutdown();
    }
}

fn instance(fullname: &str) -> &str {
    fullname
        .strip_suffix(TYPE)
        .unwrap_or(fullname)
        .trim_end_matches('.')
}

pub(crate) fn browse(on_peers: OnPeers, on_error: OnError) -> Result<Browser, String> {
    let daemon = ServiceDaemon::new().map_err(failed)?;
    let events = daemon.browse(TYPE).map_err(failed)?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || {
        let mut peers: HashMap<String, Peer> = HashMap::new();
        let apply = |peers: &mut HashMap<String, Peer>, event: ServiceEvent| match event {
            ServiceEvent::ServiceResolved(service) => {
                let name = instance(service.get_fullname()).to_string();
                let port = service.get_port();
                let found = service.get_addresses().iter().flat_map(|ip| match ip {
                    mdns_sd::ScopedIp::V4(v4) => v4
                        .interface_ids()
                        .iter()
                        .map(|interface| ((*v4.addr()).into(), interface.index))
                        .collect(),
                    _ => Vec::new(),
                });
                let addrs = super::routes(found, port, &super::super::lan::Lan::current());
                if addrs.is_empty() {
                    return false;
                }
                match super::peer_from(
                    &name,
                    |key| service.get_property_val_str(key).map(String::from),
                    service.get_hostname().to_string(),
                    port,
                    addrs,
                ) {
                    Some(peer) => super::admit(peers, peer),
                    None => false,
                }
            }
            ServiceEvent::ServiceRemoved(_, fullname) => {
                peers.remove(instance(&fullname)).is_some()
            }
            _ => false,
        };
        while !flag.load(Ordering::Acquire) {
            let mut changed = match events.recv_timeout(Duration::from_millis(250)) {
                Ok(event) => apply(&mut peers, event),
                Err(mdns_sd::RecvTimeoutError::Timeout) => false,
                Err(mdns_sd::RecvTimeoutError::Disconnected) => {
                    if !flag.load(Ordering::Acquire) {
                        on_error("Local network discovery stopped".into());
                    }
                    break;
                }
            };
            for _ in 0..256 {
                let Ok(event) = events.try_recv() else {
                    break;
                };
                changed |= apply(&mut peers, event);
            }
            if changed {
                on_peers(peers.values().cloned().collect());
            }
        }
    });
    Ok(Browser {
        daemon,
        stop,
        thread: Some(thread),
    })
}
