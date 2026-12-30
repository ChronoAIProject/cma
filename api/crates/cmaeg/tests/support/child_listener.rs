use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::net::TcpSocket;

/// Reserve a port for a child which binds a specific loopback address with
/// `SO_REUSEADDR`. Keep the wildcard socket bound without listening.
pub(crate) struct ChildListener {
    _reservation: TcpSocket,
    pub(crate) address: SocketAddr,
}

impl ChildListener {
    pub(crate) fn reserve(ip: IpAddr) -> Self {
        assert!(ip.is_loopback());
        #[cfg(target_os = "macos")]
        if ip.is_ipv6() {
            return reserve_macos_ipv6(ip);
        }
        let (reservation, wildcard) = match ip {
            IpAddr::V4(_) => (TcpSocket::new_v4(), IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            IpAddr::V6(_) => (TcpSocket::new_v6(), IpAddr::V6(Ipv6Addr::UNSPECIFIED)),
        };
        let reservation = reservation.unwrap();
        reservation.set_reuseaddr(true).unwrap();
        reservation.bind(SocketAddr::new(wildcard, 0)).unwrap();
        let address = SocketAddr::new(ip, reservation.local_addr().unwrap().port());
        Self {
            _reservation: reservation,
            address,
        }
    }
}

#[cfg(target_os = "macos")]
fn reserve_macos_ipv6(ip: IpAddr) -> ChildListener {
    // Darwin can assign the same port to a port-zero ::1 listener while a
    // wildcard IPv6 socket holds it. Choose outside the local automatic ranges.
    let ranges = std::process::Command::new("/usr/sbin/sysctl")
        .args([
            "-n",
            "net.inet.ip.portrange.first",
            "net.inet.ip.portrange.last",
            "net.inet.ip.portrange.hifirst",
            "net.inet.ip.portrange.hilast",
        ])
        .output()
        .unwrap();
    assert!(ranges.status.success(), "read Darwin automatic port ranges");
    let bounds: Vec<u16> = String::from_utf8(ranges.stdout)
        .unwrap()
        .split_whitespace()
        .map(|value| value.parse().unwrap())
        .collect();
    let [first, last, high_first, high_last] = bounds.as_slice() else {
        panic!("expected two Darwin automatic port ranges");
    };
    let automatic = *first.min(last)..=*first.max(last);
    let high = *high_first.min(high_last)..=*high_first.max(high_last);
    // Standard user ports start at 1024. Darwin can also be asked to allocate
    // from the privileged low port range, which this search already excludes.
    let first_user_port = 1024;
    let start = 20_000;
    for port in (start..=u16::MAX).chain(first_user_port..start) {
        if automatic.contains(&port) || high.contains(&port) {
            continue;
        }
        let address = SocketAddr::new(ip, port);
        let reservation = TcpSocket::new_v6().unwrap();
        reservation.set_reuseaddr(true).unwrap();
        match reservation.bind((Ipv6Addr::UNSPECIFIED, port).into()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(error) => panic!("reserve IPv6 child listener: {error}"),
        }
        let probe = TcpSocket::new_v6().unwrap();
        probe.set_reuseaddr(true).unwrap();
        match probe.bind(address) {
            Ok(()) => {
                return ChildListener {
                    _reservation: reservation,
                    address,
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(error) => panic!("check IPv6 child listener: {error}"),
        }
    }
    panic!("no available IPv6 test port outside the Darwin automatic ranges");
}

#[tokio::test]
async fn loopback_child_can_bind_while_its_port_is_reserved() {
    use tokio::net::{TcpListener, TcpStream};

    for ip in [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()] {
        let held = ChildListener::reserve(ip);
        let other = ChildListener::reserve(ip);
        assert_ne!(held.address, other.address);
        let child = TcpListener::bind(held.address).await.unwrap();
        let (client, incoming) = tokio::join!(TcpStream::connect(held.address), child.accept());
        assert_eq!(client.unwrap().peer_addr().unwrap(), held.address);
        assert_eq!(incoming.unwrap().0.local_addr().unwrap(), held.address);
    }
}
