use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn hops(n: usize) -> ClientIpSource {
    ClientIpSource::ForwardedFor {
        trusted_hops: NonZeroUsize::new(n).unwrap(),
    }
}

const PEER: &str = "10.0.0.1";

#[test]
fn peer_mode_ignores_forwarding_headers_entirely() {
    let got = resolve(ClientIpSource::Peer, &["6.6.6.6"], ip(PEER));
    assert_eq!(got, ip(PEER));
}

#[test]
fn one_trusted_proxy_uses_the_last_entry_not_a_spoofed_first_one() {
    // The client sent "6.6.6.6"; the proxy appended the address it saw.
    let got = resolve(hops(1), &["6.6.6.6, 203.0.113.9"], ip(PEER));
    assert_eq!(got, ip("203.0.113.9"));
}

#[test]
fn two_trusted_proxies_skip_the_inner_proxy_entry() {
    let got = resolve(hops(2), &["6.6.6.6, 203.0.113.9, 10.0.0.7"], ip(PEER));
    assert_eq!(got, ip("203.0.113.9"));
}

#[test]
fn multiple_header_lines_are_treated_as_one_list() {
    let got = resolve(hops(1), &["6.6.6.6", "203.0.113.9"], ip(PEER));
    assert_eq!(got, ip("203.0.113.9"));
}

#[test]
fn missing_short_or_garbage_headers_fall_back_to_the_peer() {
    assert_eq!(resolve(hops(1), &[], ip(PEER)), ip(PEER));
    assert_eq!(resolve(hops(2), &["203.0.113.9"], ip(PEER)), ip(PEER));
    assert_eq!(resolve(hops(1), &["not-an-ip"], ip(PEER)), ip(PEER));
    assert_eq!(resolve(hops(1), &["1.2.3.4,"], ip(PEER)), ip(PEER));
}

#[test]
fn ipv6_entries_are_parsed() {
    let got = resolve(hops(1), &["2001:db8::5"], ip(PEER));
    assert_eq!(got, ip("2001:db8::5"));
}
