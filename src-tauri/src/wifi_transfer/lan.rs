//! What counts as the same network for Wi-Fi transfer. A private address is
//! not enough: a VPN or a routed office network also uses them. A peer must be
//! on the subnet of an interface that reaches other devices directly, and VPN
//! tunnels, point-to-point links and Apple's peer-to-peer AWDL/LLW links don't
//! qualify. An address counts only on the interface it was found on or
//! arrived through, so a peer can't steer a connection onto another network.
//! Loopback counts only on the loopback interface, since it never leaves the
//! device.

use std::net::IpAddr;

const INDIRECT: [&str; 10] = [
    "utun", "ipsec", "ppp", "tun", "tap", "wg", "awdl", "llw", "gif", "stf",
];

struct Net {
    ip: IpAddr,
    mask: IpAddr,
    index: Option<u32>,
}

pub(crate) struct Lan {
    nets: Vec<Net>,
    loopback: Vec<u32>,
}

fn eligible(name: &str, ip: IpAddr, p2p: bool, up: bool) -> bool {
    up && !p2p
        && !ip.is_loopback()
        && super::is_local(ip)
        && !INDIRECT.iter().any(|prefix| name.starts_with(prefix))
}

fn plain(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

fn same_net(net: &Net, ip: IpAddr) -> bool {
    match (net.ip, net.mask, ip) {
        (IpAddr::V4(a), IpAddr::V4(m), IpAddr::V4(b)) => {
            u32::from(a) & u32::from(m) == u32::from(b) & u32::from(m)
        }
        (IpAddr::V6(a), IpAddr::V6(m), IpAddr::V6(b)) => {
            u128::from(a) & u128::from(m) == u128::from(b) & u128::from(m)
        }
        _ => false,
    }
}

impl Lan {
    pub(crate) fn current() -> Self {
        let mut lan = Self {
            nets: Vec::new(),
            loopback: Vec::new(),
        };
        for interface in if_addrs::get_if_addrs().unwrap_or_default() {
            let (ip, mask) = match &interface.addr {
                if_addrs::IfAddr::V4(a) => (IpAddr::V4(a.ip), IpAddr::V4(a.netmask)),
                if_addrs::IfAddr::V6(a) => (IpAddr::V6(a.ip), IpAddr::V6(a.netmask)),
            };
            if ip.is_loopback() {
                lan.loopback.extend(interface.index);
            } else if eligible(
                &interface.name,
                ip,
                interface.is_p2p(),
                interface.is_oper_up(),
            ) {
                lan.nets.push(Net {
                    ip,
                    mask,
                    index: interface.index,
                });
            }
        }
        lan
    }

    /// `(name, index, ip, mask, p2p)` per address, as `if_addrs` lists them.
    #[cfg(test)]
    pub(crate) fn of(interfaces: &[(&str, u32, &str, &str, bool)]) -> Self {
        let mut lan = Self {
            nets: Vec::new(),
            loopback: Vec::new(),
        };
        for (name, index, ip, mask, p2p) in interfaces {
            let ip: IpAddr = ip.parse().unwrap();
            if ip.is_loopback() {
                lan.loopback.push(*index);
            } else if eligible(name, ip, *p2p, true) {
                lan.nets.push(Net {
                    ip,
                    mask: mask.parse().unwrap(),
                    index: Some(*index),
                });
            }
        }
        lan
    }

    #[cfg(test)]
    pub(crate) fn loopback_index(&self) -> u32 {
        self.loopback[0]
    }

    /// Whether `ip`, found on or reached through `interface`, is on that
    /// interface's own subnet, or is loopback found on loopback.
    pub(crate) fn on_interface(&self, ip: IpAddr, interface: u32) -> bool {
        let ip = plain(ip);
        if self.loopback.contains(&interface) {
            return ip.is_loopback();
        }
        !ip.is_loopback()
            && super::is_local(ip)
            && self
                .nets
                .iter()
                .any(|net| net.index == Some(interface) && same_net(net, ip))
    }

    /// The interface a connection between this device's `local` address and
    /// `remote` runs over, if both ends are on it.
    pub(crate) fn link(&self, local: IpAddr, remote: IpAddr) -> Option<u32> {
        let (local, remote) = (plain(local), plain(remote));
        if local.is_loopback() || remote.is_loopback() {
            return (local.is_loopback() && remote.is_loopback())
                .then(|| self.loopback.first().copied())
                .flatten();
        }
        self.nets
            .iter()
            .filter(|net| net.ip == local)
            .find_map(|net| net.index.filter(|index| self.on_interface(remote, *index)))
    }

    /// This device's IPv4 addresses on the local network, with the index of
    /// the interface each is on, then loopback.
    #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
    pub(crate) fn own_ipv4(&self) -> Vec<(u32, std::net::Ipv4Addr)> {
        let lan = self
            .nets
            .iter()
            .filter_map(|net| match (net.ip, net.index) {
                (IpAddr::V4(ip), Some(index)) => Some((index, ip)),
                _ => None,
            });
        let loopback = self
            .loopback
            .iter()
            .map(|index| (*index, std::net::Ipv4Addr::LOCALHOST));
        let mut all: Vec<_> = lan.chain(loopback).collect();
        all.dedup();
        all
    }

    /// Whether Bonjour results from interface `index` can lead to a peer: it
    /// needs a local IPv4 subnet, since receivers listen on IPv4 only.
    #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
    pub(crate) fn has_interface(&self, index: u32) -> bool {
        self.loopback.contains(&index)
            || self
                .nets
                .iter()
                .any(|net| net.index == Some(index) && net.ip.is_ipv4())
    }
}
