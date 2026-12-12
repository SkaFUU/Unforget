// Nur LAN/VPN: Der Server antwortet nur Adressen aus privaten Netzen (RFC 1918, Loopback, IPv6 ULA/link-local,
// Tailscale 100.64.0.0/10). Weitere Netze ausdruecklich mit UNFORGET_ALLOW (z. B. "10.8.0.0/24,fd00::/8").
// Oeffentliche Quelladressen werden abgewiesen – auch wenn jemand einen Port freigibt.
use std::net::IpAddr;

fn in_cidr(ip: IpAddr, cidr: &str) -> bool {
    let Some((net, bits)) = cidr.trim().split_once('/') else { return false };
    let (Ok(net), Ok(bits)) = (net.parse::<IpAddr>(), bits.parse::<u32>()) else { return false };
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) if bits <= 32 => {
            let m = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            u32::from(a) & m == u32::from(n) & m
        }
        (IpAddr::V6(a), IpAddr::V6(n)) if bits <= 128 => {
            let m = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
            u128::from(a) & m == u128::from(n) & m
        }
        _ => false,
    }
}

pub fn allowed(ip: IpAddr, extra: &[String]) -> bool {
    // IPv4 in IPv6 (::ffff:192.168.1.2) wie IPv4 behandeln
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    const PRIVATE: [&str; 9] = ["127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "100.64.0.0/10", "169.254.0.0/16", "::1/128", "fc00::/7", "fe80::/10"];
    PRIVATE.iter().any(|c| in_cidr(ip, c)) || extra.iter().any(|c| in_cidr(ip, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_private_netze() {
        let ok = |s: &str| allowed(s.parse().unwrap(), &[]);
        assert!(ok("192.168.1.20") && ok("10.1.2.3") && ok("172.20.0.5") && ok("127.0.0.1") && ok("100.101.102.103"));
        assert!(ok("::1") && ok("fd12::5") && ok("fe80::1") && ok("::ffff:192.168.1.2"));
        assert!(!ok("8.8.8.8") && !ok("172.32.0.1") && !ok("2a00:1450::1") && !ok("::ffff:8.8.8.8") && !ok("100.128.0.1"));
        assert!(allowed("8.8.4.4".parse().unwrap(), &["8.8.4.0/24".into()]));
    }
}
