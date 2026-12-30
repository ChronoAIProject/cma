use std::net::{Ipv4Addr, SocketAddr};
use tokio::net::{TcpListener, TcpSocket, TcpStream};

/// Own a loopback address whose connections are refused until a server listens.
pub(crate) struct RefusingPort {
    address: SocketAddr,
    #[cfg(not(target_os = "macos"))]
    socket: TcpSocket,
    #[cfg(target_os = "macos")]
    _connection: (TcpStream, TcpStream),
}

impl RefusingPort {
    pub(crate) async fn new() -> Self {
        let socket = reusable_socket();
        socket.bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
        let address = socket.local_addr().unwrap();
        #[cfg(not(target_os = "macos"))]
        return Self { address, socket };
        #[cfg(target_os = "macos")]
        {
            // A bound idle socket on Darwin drops SYNs. Hold the local port
            // with one established connection to a private peer instead.
            // Other connection attempts find no listener and receive a reset.
            let sink = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let client = socket.connect(sink.local_addr().unwrap()).await.unwrap();
            let (peer, _) = sink.accept().await.unwrap();
            Self {
                address,
                _connection: (client, peer),
            }
        }
    }

    pub(crate) fn address(&self) -> SocketAddr {
        self.address
    }

    pub(crate) async fn assert_refused(&self) {
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            TcpStream::connect(self.address),
        )
        .await
        .expect("loopback connection should be refused promptly")
        .expect_err("reserved loopback port should refuse connections");
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionRefused);
    }

    /// Start a server while retaining ownership through its shutdown.
    #[allow(dead_code)]
    pub(crate) fn listen(&self) -> TcpListener {
        let socket = reusable_socket();
        socket.bind(self.address).unwrap();
        socket.listen(128).unwrap()
    }

    /// Start a server that owns the address for the rest of the test.
    #[allow(dead_code)]
    pub(crate) fn into_listener(self) -> TcpListener {
        #[cfg(not(target_os = "macos"))]
        return self.socket.listen(128).unwrap();
        #[cfg(target_os = "macos")]
        self.listen()
    }
}

fn reusable_socket() -> TcpSocket {
    let socket = TcpSocket::new_v4().unwrap();
    socket.set_reuseaddr(true).unwrap();
    socket
}
