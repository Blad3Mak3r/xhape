//! The network interface Art-Net and sACN leave by. A computer with a lighting network and an internet one sends a
//! broadcast by whichever the system prefers, so the user can choose. The choice belongs to the computer and to the
//! whole process: every [`DmxSink`](crate::dmx::DmxSink) follows it, also while it runs.

use std::io;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// An interface of this computer and its IPv4 address. Both are kept: the address changes with DHCP and the name can
/// when an adapter moves to another port, so either finds it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterface {
    pub name: String,
    pub address: Ipv4Addr,
}

/// The interfaces that are connected and have an IPv4 address, by name; an adapter with two addresses is there twice.
/// The loopback is left out: a destination on this computer never needs it chosen.
pub fn interfaces() -> io::Result<Vec<NetworkInterface>> {
    let mut found: Vec<_> = if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|i| i.is_oper_up() && !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(NetworkInterface {
                name: i.name,
                address: v4.ip,
            }),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect();
    found.sort_by(|a, b| (&a.name, a.address).cmp(&(&b.name, b.address)));
    Ok(found)
}

/// Which of `connected` is `chosen` now: the same one, else the one of that name, else the one with that address.
pub fn position(chosen: &NetworkInterface, connected: &[NetworkInterface]) -> Option<usize> {
    let find = |same: &dyn Fn(&NetworkInterface) -> bool| connected.iter().position(same);
    find(&|i| i == chosen)
        .or_else(|| find(&|i| i.name == chosen.name))
        .or_else(|| find(&|i| i.address == chosen.address))
}

static CHOSEN: Mutex<Option<NetworkInterface>> = Mutex::new(None);
static VERSION: AtomicU64 = AtomicU64::new(0);

/// Sets the interface to send by; `None` leaves it to the system.
pub fn choose(interface: Option<NetworkInterface>) {
    *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) = interface;
    VERSION.fetch_add(1, Ordering::Release);
}

/// Changes with every [`choose`], so an open socket knows it has to be opened again.
pub(crate) fn version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

/// A socket that sends to `target` by the chosen interface. It fails while that interface is not connected, rather
/// than sending the show to another network.
pub(crate) fn sender(target: Ipv4Addr) -> io::Result<UdpSocket> {
    let chosen = CHOSEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    match chosen {
        // This computer is not reached by any interface, and Windows refuses to try from one.
        Some(chosen) if !target.is_loopback() => {
            let connected = interfaces()?;
            let at = position(&chosen, &connected).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("the network interface {} is not connected", chosen.name),
                )
            })?;
            open(connected[at].address, target)
        }
        _ => open(Ipv4Addr::UNSPECIFIED, target),
    }
}

fn open(local: Ipv4Addr, target: Ipv4Addr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind((local, 0))?;
    // Art-Net is often broadcast; a full send buffer must drop the frame, not hold the thread.
    socket.set_broadcast(true)?;
    socket.set_nonblocking(true)?;
    if target.is_multicast() && !local.is_unspecified() {
        socket2::SockRef::from(&socket).set_multicast_if_v4(&local)?;
    }
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(name: &str, last: u8) -> NetworkInterface {
        NetworkInterface {
            name: name.into(),
            address: Ipv4Addr::new(10, 0, 0, last),
        }
    }

    #[test]
    fn a_chosen_interface_should_be_found_by_itself_then_its_name_then_its_address() {
        let connected = [interface("a", 1), interface("b", 2), interface("b", 3)];
        assert_eq!(position(&interface("b", 3), &connected), Some(2));
        assert_eq!(position(&interface("b", 9), &connected), Some(1), "DHCP");
        assert_eq!(position(&interface("z", 1), &connected), Some(0), "renamed");
        assert_eq!(position(&interface("z", 9), &connected), None);
    }

    #[test]
    fn a_socket_should_leave_by_the_address_it_is_given_also_to_a_multicast_group() {
        for target in [Ipv4Addr::BROADCAST, Ipv4Addr::new(239, 255, 0, 1)] {
            let socket = open(Ipv4Addr::LOCALHOST, target).unwrap();
            assert_eq!(socket.local_addr().unwrap().ip(), Ipv4Addr::LOCALHOST);
        }
        let socket = open(Ipv4Addr::LOCALHOST, Ipv4Addr::new(239, 255, 0, 1)).unwrap();
        assert_eq!(
            socket2::SockRef::from(&socket).multicast_if_v4().unwrap(),
            Ipv4Addr::LOCALHOST
        );
    }
}
