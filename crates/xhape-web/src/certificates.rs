//! The certificates of this computer, for the pages that a browser only trusts over HTTPS: those that use a camera.
//!
//! No public authority gives a certificate to a local address, so Xhape is its own. A browser warns the first time, and
//! goes on if its owner says so; a device where the authority is installed does not warn. The authority is made once
//! for each computer. It can only vouch for private addresses and for the name of this computer on the local network,
//! so whoever stole its key could not pass for a site of the internet on the devices that trust it.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, PoisonError};

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints, SanType,
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

/// How long the authority lasts: installing it again on every device is a nuisance.
const AUTHORITY_DAYS: i64 = 20 * 365;
/// How long the certificate of an address lasts; Apple takes no more than 825 days.
const ADDRESS_DAYS: i64 = 390;
/// One that has less than this left is made again.
const RENEW_DAYS: i64 = 30;
/// The clock of a phone can be behind this one's.
const EARLIER: Duration = Duration::days(2);
/// Addresses whose certificate is kept, the last ones used.
const MAX_ADDRESSES: usize = 16;

/// The networks the authority can vouch for: private, link-local, shared and this computer.
const NETWORKS: [([u8; 4], u8); 6] = [
    ([10, 0, 0, 0], 8),
    ([172, 16, 0, 0], 12),
    ([192, 168, 0, 0], 16),
    ([169, 254, 0, 0], 16),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
];

/// What is kept between runs. It holds private keys: only the user may read it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    /// What the authority is called, different on each computer.
    name: String,
    /// The name of this computer on the local network, the only one the authority vouches for. An authority from before
    /// there was one cannot be read, so it is replaced.
    host: String,
    key: String,
    certificate: String,
    #[serde(default)]
    addresses: Vec<Address>,
}

/// The certificate of one address of this computer. It is kept because a browser that was told to trust it asks again
/// when it changes.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Address {
    ip: Ipv4Addr,
    key: String,
    certificate: String,
    /// When it is no longer valid, in seconds since 1970.
    until: i64,
}

type Failure = Box<dyn std::error::Error + Send + Sync>;

pub struct Certificates {
    kept: Mutex<Kept>,
    /// What each address answers with, by the certificate it has now.
    configs: Mutex<HashMap<Ipv4Addr, (i64, Arc<ServerConfig>)>>,
    save: Box<dyn Fn(&Kept) + Send + Sync>,
}

impl Certificates {
    /// With those of an earlier run, or new ones when there are none or they are of no use. `save` keeps them whenever
    /// they change.
    pub fn new(
        kept: Option<Kept>,
        save: impl Fn(&Kept) + Send + Sync + 'static,
    ) -> Result<Self, Failure> {
        let usable = kept.filter(|kept| {
            KeyPair::from_pem(&kept.key).is_ok()
                && CertificateDer::from_pem_slice(kept.certificate.as_bytes()).is_ok()
        });
        let kept = match usable {
            Some(kept) => kept,
            None => {
                let kept = authority()?;
                save(&kept);
                kept
            }
        };
        Ok(Self {
            kept: Mutex::new(kept),
            configs: Mutex::default(),
            save: Box::new(save),
        })
    }

    /// The certificate of the authority, to install on a device.
    pub fn authority(&self) -> Option<Vec<u8>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let certificate = CertificateDer::from_pem_slice(kept.certificate.as_bytes()).ok()?;
        Some(certificate.to_vec())
    }

    /// The name this computer has on the local network, such as `xhape-1a2b.local`: it stays when its address changes.
    pub fn host(&self) -> String {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.host.clone()
    }

    /// What to answer a browser that reached this computer at `ip` with.
    pub(crate) fn config(&self, ip: Ipv4Addr) -> Result<Arc<ServerConfig>, Failure> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let soon = (OffsetDateTime::now_utc() + Duration::days(RENEW_DAYS)).unix_timestamp();
        let found = kept
            .addresses
            .iter()
            .position(|a| a.ip == ip && a.until > soon);
        let address = match found {
            Some(at) => kept.addresses[at].clone(),
            None => {
                let new = vouch(&kept, ip)?;
                kept.addresses.retain(|address| address.ip != ip);
                if kept.addresses.len() >= MAX_ADDRESSES {
                    kept.addresses.remove(0);
                }
                kept.addresses.push(new.clone());
                (self.save)(&kept);
                new
            }
        };
        let mut configs = self.configs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((until, config)) = configs.get(&ip)
            && *until == address.until
        {
            return Ok(Arc::clone(config));
        }
        let chain = vec![
            CertificateDer::from_pem_slice(address.certificate.as_bytes())?,
            CertificateDer::from_pem_slice(kept.certificate.as_bytes())?,
        ];
        let key = PrivateKeyDer::from_pem_slice(address.key.as_bytes())?;
        let mut config =
            ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_single_cert(chain, key)?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);
        configs.insert(ip, (address.until, Arc::clone(&config)));
        Ok(config)
    }
}

fn named(name: &str) -> DistinguishedName {
    let mut distinguished = DistinguishedName::new();
    distinguished.push(DnType::CommonName, name);
    distinguished
}

fn authority_params(name: &str, host: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = named(name);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    // With one name permitted, every other is refused.
    let mut permitted = vec![GeneralSubtree::DnsName(host.into())];
    permitted.extend(NETWORKS.map(|(address, prefix)| {
        GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix(address, prefix))
    }));
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: permitted,
        excluded_subtrees: Vec::new(),
    });
    params
}

fn authority() -> Result<Kept, Failure> {
    let mut mark = [0; 2];
    getrandom::fill(&mut mark)?;
    let mark = u16::from_le_bytes(mark);
    let name = format!("Xhape web remote {mark:04X}");
    let host = format!("xhape-{mark:04x}.local");
    let key = KeyPair::generate()?;
    let mut params = authority_params(&name, &host);
    let now = OffsetDateTime::now_utc();
    params.not_before = now - EARLIER;
    params.not_after = now + Duration::days(AUTHORITY_DAYS);
    let certificate = params.self_signed(&key)?.pem();
    Ok(Kept {
        name,
        host,
        key: key.serialize_pem(),
        certificate,
        addresses: Vec::new(),
    })
}

/// A certificate for `ip` and the name of this computer, signed by the authority of `kept`.
fn vouch(kept: &Kept, ip: Ipv4Addr) -> Result<Address, Failure> {
    let issuer = Issuer::new(
        authority_params(&kept.name, &kept.host),
        KeyPair::from_pem(&kept.key)?,
    );
    let key = KeyPair::generate()?;
    let now = OffsetDateTime::now_utc();
    let mut params = CertificateParams::default();
    params.distinguished_name = named(&format!("Xhape {ip}"));
    params.subject_alt_names = vec![
        SanType::IpAddress(ip.into()),
        SanType::DnsName(kept.host.as_str().try_into()?),
    ];
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    params.not_before = now - EARLIER;
    params.not_after = now + Duration::days(ADDRESS_DAYS);
    Ok(Address {
        ip,
        certificate: params.signed_by(&key, &issuer)?.pem(),
        key: key.serialize_pem(),
        until: params.not_after.unix_timestamp(),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const HOME: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 10);

    #[test]
    fn certificates_should_stay_the_same_between_runs() {
        let last = Arc::new(Mutex::new(None));
        let saves = Arc::new(AtomicUsize::new(0));
        let open = |kept| {
            let (last, saves) = (Arc::clone(&last), Arc::clone(&saves));
            Certificates::new(kept, move |kept| {
                *last.lock().unwrap() = Some(kept.clone());
                saves.fetch_add(1, Ordering::Relaxed);
            })
            .unwrap()
        };
        let first = open(None);
        let config = first.config(HOME).unwrap();
        assert!(Arc::ptr_eq(&config, &first.config(HOME).unwrap()));
        assert_eq!(
            saves.load(Ordering::Relaxed),
            2,
            "the authority and the address"
        );

        let text = serde_json::to_string(&*last.lock().unwrap()).unwrap();
        let again = open(serde_json::from_str(&text).unwrap());
        again.config(HOME).unwrap();
        assert_eq!(again.authority(), first.authority());
        assert_eq!(saves.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn one_about_to_expire_should_be_made_again() {
        let certificates = Certificates::new(None, |_| {}).unwrap();
        certificates.config(HOME).unwrap();
        certificates.kept.lock().unwrap().addresses[0].until =
            OffsetDateTime::now_utc().unix_timestamp();
        certificates.config(HOME).unwrap();
        let kept = certificates.kept.lock().unwrap();
        assert_eq!(kept.addresses.len(), 1);
        assert!(kept.addresses[0].until > OffsetDateTime::now_utc().unix_timestamp());
    }

    #[test]
    fn an_authority_without_a_name_for_the_computer_should_not_be_read() {
        let mut kept = serde_json::to_value(authority().unwrap()).unwrap();
        assert!(serde_json::from_value::<Kept>(kept.clone()).is_ok());
        kept.as_object_mut().unwrap().remove("host");
        assert!(serde_json::from_value::<Kept>(kept).is_err());
    }

    #[test]
    fn what_cannot_be_read_should_be_replaced() {
        let mut kept = authority().unwrap();
        kept.key = "broken".into();
        let certificates = Certificates::new(Some(kept.clone()), |_| {}).unwrap();
        assert_ne!(certificates.kept.lock().unwrap().key, kept.key);
        certificates.config(HOME).unwrap();
    }
}
