//! Brother scanners on the network, from what they announce of themselves.

use std::collections::BTreeMap;
use std::net::IpAddr;

use super::{BACKEND, wire};
use crate::mdns::{self, Service};
use crate::proto::Device;

const SERVICE: &str = "_scanner._tcp";

/// How well an address serves to reach a scanner; `None` when it does not.
fn rank(address: &str) -> Option<u8> {
    match address.parse().ok()? {
        IpAddr::V4(_) => Some(0),
        // A link's own address cannot be used without saying which link.
        IpAddr::V6(v6) => (!v6.is_unicast_link_local()).then_some(1),
    }
}

/// The scanners among what is announced: Brother's, with a feeder and no glass,
/// which is what is spoken to directly here.
pub fn scanners(announced: &[Service]) -> Vec<Device> {
    let mut found: BTreeMap<String, (u8, Device)> = BTreeMap::new();
    for record in announced {
        let is = |key, value: &str| {
            record
                .value(key)
                .is_some_and(|v| v.eq_ignore_ascii_case(value))
        };
        if record.kind != SERVICE || !is("mfg", "Brother") || !is("feeder", "T") {
            continue;
        }
        let Some(rank) = rank(&record.address).filter(|_| !is("flatbed", "T")) else {
            continue;
        };
        let address = &record.address;
        let name = match record.port {
            0 | wire::PORT => format!("{BACKEND}:{address}"),
            port if address.contains(':') => format!("{BACKEND}:[{address}]:{port}"),
            port => format!("{BACKEND}:{address}:{port}"),
        };
        let device = Device {
            name,
            vendor: "Brother".into(),
            model: record.value("mdl").unwrap_or(&record.name).to_owned(),
            // The address first of all words, as `airscan` gives it.
            kind: format!("ip={address} network"),
        };
        if found.get(&record.name).is_none_or(|(best, _)| rank < *best) {
            found.insert(record.name.clone(), (rank, device));
        }
    }
    found.into_values().map(|(_, device)| device).collect()
}

/// Asks what is announced. Nothing where there is no Avahi.
pub fn find() -> Vec<Device> {
    scanners(&mdns::heard(&[SERVICE]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, address: &str, port: u16, words: &str) -> String {
        format!("=;eth0;IPv4;{name};_scanner._tcp;local;host.local;{address};{port};{words}")
    }

    const FED: &str = r#""mfg=Brother" "mdl=ADS-0000X" "feeder=T" "flatbed=F""#;

    #[test]
    fn a_brother_with_a_feeder_is_listed_once_with_its_address() {
        let said = [
            "+;eth0;IPv4;Brother\\032One;_scanner._tcp;local".to_owned(),
            line("Brother\\032One", "fe80::1", 54921, FED),
            line("Brother\\032One", "2001:db8::7", 54921, FED),
            line("Brother\\032One", "192.0.2.7", 54921, FED),
            line("Other", "192.0.2.8", 54921, r#""mfg=Example" "feeder=T""#),
            line(
                "Glass",
                "192.0.2.9",
                54921,
                r#""mfg=Brother" "feeder=T" "flatbed=T""#,
            ),
            line("Bare", "192.0.2.10", 54921, r#""mfg=Brother""#),
        ]
        .join("\n");
        assert_eq!(
            scanners(&mdns::read(&said)),
            [Device {
                name: "brother-net:192.0.2.7".into(),
                vendor: "Brother".into(),
                model: "ADS-0000X".into(),
                kind: "ip=192.0.2.7 network".into(),
            }]
        );
        assert_eq!(
            crate::search::address(&scanners(&mdns::read(&said))[0]),
            Some("192.0.2.7")
        );
    }
}
