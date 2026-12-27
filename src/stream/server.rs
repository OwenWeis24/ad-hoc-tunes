use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_CLIENTS: usize = 4;
const MAX_REQUEST: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// How often a blocked write looks at the stop flag.
const TICK: Duration = Duration::from_millis(100);

/// Writes the complete resource, from its first byte, on every call.
pub type WriteBody = dyn Fn(&mut dyn Write) -> io::Result<()> + Send + Sync;

/// Serves one WAV resource of known length to one receiver. The receiver sets
/// the pace: a full socket blocks only its own connection thread. Dropping the
/// server ends every connection.
pub struct StreamServer {
    address: SocketAddrV4,
    shared: Arc<Shared>,
    accepting: Option<JoinHandle<()>>,
}

struct Shared {
    path: String,
    receiver: Ipv4Addr,
    length: u64,
    body: Box<WriteBody>,
    stop: AtomicBool,
    clients: AtomicUsize,
    opened: AtomicBool,
    sent: AtomicU64,
    completed: AtomicUsize,
    refused: Mutex<Option<IpAddr>>,
}

impl StreamServer {
    /// Listens before returning, so the URL works as soon as it is known.
    pub fn start(
        address: SocketAddrV4,
        receiver: Ipv4Addr,
        length: u64,
        body: Box<WriteBody>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        let address = SocketAddrV4::new(*address.ip(), listener.local_addr()?.port());
        let shared = Arc::new(Shared {
            path: format!("/stream/{:016x}.wav", RandomState::new().hash_one(address)),
            receiver,
            length,
            body,
            stop: AtomicBool::new(false),
            clients: AtomicUsize::new(0),
            opened: AtomicBool::new(false),
            sent: AtomicU64::new(0),
            completed: AtomicUsize::new(0),
            refused: Mutex::new(None),
        });
        let accepting = thread::spawn({
            let shared = Arc::clone(&shared);
            move || accept(&listener, &shared)
        });
        Ok(Self {
            address,
            shared,
            accepting: Some(accepting),
        })
    }

    pub fn url(&self) -> String {
        format!("http://{}{}", self.address, self.shared.path)
    }

    /// `None` until the receiver requests the stream, then the bytes handed to
    /// TCP. That can run ahead of the receiver by the socket's send buffer.
    pub fn sent_bytes(&self) -> Option<u64> {
        self.shared
            .opened
            .load(Ordering::Acquire)
            .then(|| self.shared.sent.load(Ordering::Relaxed))
    }

    /// Whether the whole resource was sent at least once and the receiver did
    /// not hang up with part of it unread.
    pub fn completed(&self) -> bool {
        self.shared.completed.load(Ordering::Acquire) > 0
    }

    /// The last address turned away for not being the receiver.
    pub fn refused(&self) -> Option<IpAddr> {
        *self
            .shared
            .refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for StreamServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // Wakes the accept call.
        let _ = TcpStream::connect_timeout(&self.address.into(), Duration::from_secs(1));
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
    }
}

fn accept(listener: &TcpListener, shared: &Shared) {
    thread::scope(|scope| {
        loop {
            let connection = listener.accept();
            if shared.stop.load(Ordering::Acquire) {
                return;
            }
            match connection {
                Ok((socket, peer)) if peer.ip() == shared.receiver => {
                    if shared.clients.fetch_add(1, Ordering::Relaxed) >= MAX_CLIENTS {
                        shared.clients.fetch_sub(1, Ordering::Relaxed);
                        continue;
                    }
                    scope.spawn(move || {
                        // A failed connection is visible as missing bytes.
                        let _ = serve(&socket, shared);
                        shared.clients.fetch_sub(1, Ordering::Relaxed);
                    });
                }
                Ok((_, peer)) => {
                    *shared
                        .refused
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(peer.ip());
                }
                // Out of file descriptors, for example: do not spin.
                Err(_) => thread::sleep(TICK),
            }
        }
    });
}

fn serve(socket: &TcpStream, shared: &Shared) -> io::Result<()> {
    socket.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    socket.set_write_timeout(Some(TICK))?;
    let request = read_request(socket)?;
    let mut words = request.split(' ');
    let (method, path) = (words.next(), words.next());
    let mut out = Out { socket, shared };

    let status = match (method, path) {
        (_, Some(path)) if path != shared.path => "404 Not Found",
        (Some("GET" | "HEAD"), Some(_)) => "200 OK",
        _ => "405 Method Not Allowed",
    };
    if status != "200 OK" {
        return out.write_all(
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        );
    }
    out.write_all(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            shared.length
        )
        .as_bytes(),
    )?;
    if method == Some("GET") {
        shared.opened.store(true, Ordering::Release);
        (shared.body)(&mut Counted(out))?;
        shared.completed.fetch_add(1, Ordering::Release);
        if hung_up_early(socket, shared) {
            shared.completed.fetch_sub(1, Ordering::Release);
        }
    }
    Ok(())
}

/// Waits for the receiver to close. The kernel resets the connection if it does
/// so with audio unread, which the byte count alone cannot show.
fn hung_up_early(mut socket: &TcpStream, shared: &Shared) -> bool {
    if socket.shutdown(Shutdown::Write).is_err() || socket.set_read_timeout(Some(TICK)).is_err() {
        return true;
    }
    let mut ignored = [0; 256];
    while !shared.stop.load(Ordering::Acquire) {
        match socket.read(&mut ignored) {
            Ok(0) => return false,
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(_) => return true,
        }
    }
    false
}

/// Returns the request line, after reading up to the end of the headers.
fn read_request(mut socket: &TcpStream) -> io::Result<String> {
    let mut request = Vec::new();
    let mut block = [0; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = socket.read(&mut block)?;
        if read == 0 || request.len() + read > MAX_REQUEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        request.extend_from_slice(&block[..read]);
    }
    let line = request.split(|byte| *byte == b'\r').next();
    Ok(String::from_utf8_lossy(line.unwrap_or_default()).into_owned())
}

/// A socket whose writes wait for the receiver but give up on shutdown.
struct Out<'a> {
    socket: &'a TcpStream,
    shared: &'a Shared,
}

impl Write for Out<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            if self.shared.stop.load(Ordering::Acquire) {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            match self.socket.write(bytes) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                result => return result,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Counted<'a>(Out<'a>);

impl Write for Counted<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.0.write(bytes)?;
        self.0
            .shared
            .sent
            .fetch_add(written as u64, Ordering::Relaxed);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The local address that reaches `receiver`, which is the one to give it.
pub fn local_address_towards(receiver: SocketAddrV4) -> io::Result<Ipv4Addr> {
    let probe = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    // Connecting a UDP socket only selects a route; nothing is sent.
    probe.connect(receiver)?;
    match probe.local_addr()? {
        SocketAddr::V4(address) => Ok(*address.ip()),
        SocketAddr::V6(_) => Err(io::ErrorKind::AddrNotAvailable.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

    fn server(receiver: Ipv4Addr, length: usize) -> StreamServer {
        let body = move |out: &mut dyn Write| out.write_all(&vec![7; length]);
        let address = SocketAddrV4::new(HERE, 0);
        StreamServer::start(address, receiver, length as u64, Box::new(body)).unwrap()
    }

    fn ask(server: &StreamServer, request: &str) -> String {
        let mut socket = TcpStream::connect(server.address).unwrap();
        socket.write_all(request.as_bytes()).unwrap();
        let mut response = Vec::new();
        let _ = socket.read_to_end(&mut response);
        String::from_utf8(response).unwrap()
    }

    #[test]
    fn serves_only_its_own_path_and_methods() {
        let server = server(HERE, 1000);
        let path = &server.shared.path;
        assert!(ask(&server, "GET / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
        assert!(ask(&server, &format!("POST {path} HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 405"));
        assert_eq!(ask(&server, &"x".repeat(MAX_REQUEST + 1)), "");

        let head = ask(&server, &format!("HEAD {path} HTTP/1.1\r\n\r\n"));
        assert!(head.contains("Content-Length: 1000\r\n") && head.ends_with("\r\n\r\n"));
        assert_eq!(server.sent_bytes(), None, "only a GET takes the stream");

        let got = ask(&server, &format!("GET {path} HTTP/1.1\r\n\r\n"));
        assert!(got.ends_with(&"\x07".repeat(1000)));
        assert_eq!(server.sent_bytes(), Some(1000));
    }

    #[test]
    fn other_machines_are_refused_and_named() {
        let server = server(Ipv4Addr::new(192, 0, 2, 202), 10);
        let request = format!("GET {} HTTP/1.1\r\n\r\n", server.shared.path);
        assert_eq!(ask(&server, &request), "");
        assert_eq!(server.refused(), Some(HERE.into()));
        assert_eq!(server.sent_bytes(), None);
    }

    #[test]
    fn shutdown_does_not_wait_for_a_receiver_that_stopped_reading() {
        let server = server(HERE, 64 * 1024 * 1024);
        let mut socket = TcpStream::connect(server.address).unwrap();
        let request = format!("GET {} HTTP/1.1\r\n\r\n", server.shared.path);
        socket.write_all(request.as_bytes()).unwrap();
        while server.sent_bytes().unwrap_or(0) == 0 {
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        drop(server);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
