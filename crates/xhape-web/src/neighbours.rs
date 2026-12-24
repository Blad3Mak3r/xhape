//! The hardware address of a device of the same network, from the table the system keeps of its neighbours. A browser
//! never says it. A device behind a router has none, and phones make one up for each network.

use std::fmt;
use std::net::Ipv4Addr;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Mac(pub [u8; 6]);

impl Mac {
    /// Whether the device made it up, as phones do, rather than its maker.
    pub fn is_private(self) -> bool {
        self.0[0] & 2 != 0
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{g:02X}")
    }
}

impl From<Mac> for String {
    fn from(mac: Mac) -> Self {
        mac.to_string()
    }
}

#[derive(Debug)]
pub struct NotAMac;

impl fmt::Display for NotAMac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a hardware address")
    }
}

impl std::error::Error for NotAMac {}

impl FromStr for Mac {
    type Err = NotAMac;

    fn from_str(text: &str) -> Result<Self, NotAMac> {
        let mut bytes = [0; 6];
        let mut parts = text.split(':');
        for byte in &mut bytes {
            let part = parts.next().ok_or(NotAMac)?;
            *byte = u8::from_str_radix(part, 16).map_err(|_| NotAMac)?;
        }
        if parts.next().is_some() {
            return Err(NotAMac);
        }
        Ok(Self(bytes))
    }
}

impl TryFrom<String> for Mac {
    type Error = NotAMac;

    fn try_from(text: String) -> Result<Self, NotAMac> {
        text.parse()
    }
}

/// The hardware address of `ip`, when the system knows it.
pub fn mac_of(ip: Ipv4Addr) -> Option<Mac> {
    if ip.is_loopback() {
        return None;
    }
    system::mac_of(ip).filter(|mac| mac.0 != [0; 6])
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;

    pub fn mac_of(ip: Ipv4Addr) -> Option<Mac> {
        find(&std::fs::read_to_string("/proc/net/arp").ok()?, ip)
    }

    /// The columns are the address, the hardware type, flags, the hardware address, a mask and the interface.
    pub(super) fn find(table: &str, ip: Ipv4Addr) -> Option<Mac> {
        table.lines().skip(1).find_map(|line| {
            let mut columns = line.split_whitespace();
            (columns.next()?.parse() == Ok(ip)).then_some(())?;
            columns.nth(2)?.parse().ok()
        })
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIpNetTable2, MIB_IPNET_TABLE2,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    pub fn mac_of(ip: Ipv4Addr) -> Option<Mac> {
        let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
        // SAFETY: the call writes a table of its own to `table`, or fails and leaves it null.
        if unsafe { GetIpNetTable2(AF_INET, &mut table) } != 0 || table.is_null() {
            return None;
        }
        // SAFETY: the system filled `NumEntries` rows after the header, and they live until the table is freed below.
        let rows = unsafe {
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
        };
        let found = rows
            .iter()
            .filter(|row| row.PhysicalAddressLength == 6)
            .find(|row| {
                // SAFETY: only IPv4 rows were asked for, and the address is plain bytes whichever way it is read.
                let address = unsafe { row.Address.Ipv4.sin_addr.S_un.S_addr };
                Ipv4Addr::from(address.to_ne_bytes()) == ip
            })
            .and_then(|row| row.PhysicalAddress[..6].try_into().ok())
            .map(Mac);
        // SAFETY: `table` came from `GetIpNetTable2` and `rows` is not used again.
        unsafe { FreeMibTable(table.cast()) };
        found
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    use super::*;

    pub fn mac_of(_ip: Ipv4Addr) -> Option<Mac> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_should_read_what_it_writes() {
        let mac: Mac = "0a:1B:2c:3d:4e:5f".parse().unwrap();
        assert_eq!(mac.to_string(), "0A:1B:2C:3D:4E:5F");
        assert!(mac.is_private());
        assert!("0a:1b:2c".parse::<Mac>().is_err());
        assert!("0a:1b:2c:3d:4e:5f:60".parse::<Mac>().is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn find_should_read_the_row_of_the_address() {
        let table = "IP address       HW type     Flags       HW address            Mask     Device\n\
            192.168.1.2      0x1         0x2         a4:83:e7:00:11:22     *        wlan0\n\
            192.168.1.20     0x1         0x2         3c:06:30:aa:bb:cc     *        wlan0\n";
        let found = system::find(table, Ipv4Addr::new(192, 168, 1, 20)).unwrap();
        assert_eq!(found.to_string(), "3C:06:30:AA:BB:CC");
        assert_eq!(system::find(table, Ipv4Addr::new(192, 168, 1, 3)), None);
    }
}
