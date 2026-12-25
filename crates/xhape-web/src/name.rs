//! The name of this computer on the local network, answered through multicast DNS. Its address can change from one day
//! to the next; a page that a device keeps as an app needs one that does not.

use std::net::SocketAddrV4;

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};

/// The name while it is answered. Dropping it says goodbye.
pub struct Announced(ServiceDaemon);

impl Announced {
    /// Answers `host`, which ends in `.local`, with the address of the network each question comes from. An `address`
    /// that is not the unspecified one limits it to its network.
    pub fn new(host: &str, address: SocketAddrV4) -> Result<Self, mdns_sd::Error> {
        let this = Self(ServiceDaemon::new()?);
        // The server only listens on IPv4: another address would lead nowhere.
        if address.ip().is_unspecified() {
            this.0.disable_interface(IfKind::IPv6)?;
        } else {
            this.0.disable_interface(IfKind::All)?;
            this.0
                .enable_interface(IfKind::Addr((*address.ip()).into()))?;
        }
        let label = host.trim_end_matches(".local");
        let mut service = ServiceInfo::new(
            "_http._tcp.local.",
            label,
            &format!("{host}."),
            (),
            address.port(),
            None,
        )?
        .enable_addr_auto();
        // Another name would not be the one of the certificate.
        service.set_requires_probe(false);
        this.0.register(service)?;
        Ok(this)
    }
}

impl Drop for Announced {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}
