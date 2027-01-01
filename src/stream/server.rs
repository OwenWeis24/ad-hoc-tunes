use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_CLIENTS: usize = 4;
const MAX_REQUEST: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// How often a blocked write looks at the stop flag.
const TICK: Duration = Duration::from_millis(100);
/// How often a full socket is tried again on Windows.
const RETRY: Duration = Duration::from_millis(5);

/// The send buffer for live audio. The kernel would otherwise let it grow to
/// megabytes, and after a network fault all of that would play late. The kernel
/// doubles this number and charges its own overhead to it.
const LIVE_SEND_BUFFER: usize = 32 * 1024;

/// Writes the resource from the given byte to its end. For stored audio, every
/// call must produce the same bytes for the same position. For live audio the
/// position is always 0.
pub type WriteBody = dyn Fn(u64, &mut dyn Write) -> io::Result<()> + Send + Sync;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Any part can be sent again, as a speaker may ask after a pause.
    Stored,
    /// Every request gets a new stream that begins now.
    Live,
}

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
    kind: Kind,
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
        kind: Kind,
        body: Box<WriteBody>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        let address = SocketAddrV4::new(*address.ip(), listener.local_addr()?.port());
        let shared = Arc::new(Shared {
            path: format!("/stream/{:016x}.wav", RandomState::new().hash_one(address)),
            receiver,
            length,
            kind,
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

    /// Whether the resource was sent up to its end at least once and the receiver did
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
    if shared.kind == Kind::Live {
        socket2::SockRef::from(socket).set_send_buffer_size(LIVE_SEND_BUFFER)?;
    }
    let request = read_request(socket)?;
    // A write that times out on Windows may have sent some of its bytes without
    // saying so, and the stream would be wrong from there on.
    if cfg!(windows) {
        socket.set_nonblocking(true)?;
    } else {
        socket.set_write_timeout(Some(TICK))?;
    }
    let mut words = request.split(' ');
    let (method, path) = (words.next(), words.next());
    let mut out = Out { socket, shared };

    let length = shared.length;
    let (status, range) = match (method, path) {
        (_, Some(path)) if path != shared.path => ("404 Not Found", None),
        (Some("GET" | "HEAD"), Some(_)) => match requested_range(&request, length) {
            _ if shared.kind == Kind::Live => ("200 OK", Some(0..length)),
            None => ("200 OK", Some(0..length)),
            Some(Some(range)) => ("206 Partial Content", Some(range)),
            Some(None) => ("416 Range Not Satisfiable", None),
        },
        _ => ("405 Method Not Allowed", None),
    };
    let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    match &range {
        Some(range) => {
            let ranges = match shared.kind {
                Kind::Stored => "bytes",
                Kind::Live => "none",
            };
            head += &format!(
                "Content-Type: audio/wav\r\nAccept-Ranges: {ranges}\r\nContent-Length: {}\r\n",
                range.end - range.start
            );
            if status.starts_with("206") {
                let last = range.end - 1;
                head += &format!("Content-Range: bytes {}-{last}/{length}\r\n", range.start);
            }
        }
        None if status.starts_with("416") => {
            head += &format!("Content-Length: 0\r\nContent-Range: bytes */{length}\r\n");
        }
        None => head += "Content-Length: 0\r\n",
    }
    out.write_all((head + "\r\n").as_bytes())?;

    let Some(range) = range.filter(|_| method == Some("GET")) else {
        return Ok(());
    };
    shared.opened.store(true, Ordering::Release);
    let mut body = Body {
        out,
        left: range.end - range.start,
    };
    let result = (shared.body)(range.start, &mut body);
    if body.left > 0 {
        return result.and(Err(io::ErrorKind::UnexpectedEof.into()));
    }
    if range.end == length {
        shared.completed.fetch_add(1, Ordering::Release);
        if hung_up_early(socket, shared) {
            shared.completed.fetch_sub(1, Ordering::Release);
        }
    }
    Ok(())
}

/// The bytes asked for by a `Range` header: `None` without a usable one, which
/// means everything, and `Some(None)` if it lies outside the resource.
fn requested_range(request: &str, length: u64) -> Option<Option<Range<u64>>> {
    let (_, value) = request
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("range"))?;
    // Several ranges at once would need a multipart answer. HTTP allows
    // ignoring the header instead.
    let (first, last) = value.trim().strip_prefix("bytes=")?.split_once('-')?;
    let range = match (first.parse::<u64>(), last.parse::<u64>()) {
        (Ok(first), Ok(last)) if first <= last => first..last.saturating_add(1).min(length),
        (Ok(first), Err(_)) if last.is_empty() => first..length,
        (Err(_), Ok(count)) if first.is_empty() => length.saturating_sub(count)..length,
        _ => return None,
    };
    Some((!range.is_empty()).then_some(range))
}

/// Waits for the receiver to close. The kernel resets the connection if it does
/// so with audio unread, which the byte count alone cannot show.
fn hung_up_early(mut socket: &TcpStream, shared: &Shared) -> bool {
    let waiting = socket
        .set_nonblocking(false)
        .and_then(|()| socket.set_read_timeout(Some(TICK)));
    if socket.shutdown(Shutdown::Write).is_err() || waiting.is_err() {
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

/// Returns the request line and headers.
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
    Ok(String::from_utf8_lossy(&request).into_owned())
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
                    ) =>
                {
                    if cfg!(windows) {
                        thread::sleep(RETRY);
                    }
                }
                result => return result,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Counts what is sent and refuses anything beyond the requested range.
struct Body<'a> {
    out: Out<'a>,
    left: u64,
}

impl Write for Body<'_> {
    /// Returns 0 once the range is complete, which ends the caller's writing.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let fitting = usize::try_from(self.left).unwrap_or(usize::MAX);
        let bytes = &bytes[..bytes.len().min(fitting)];
        if bytes.is_empty() {
            return Ok(0);
        }
        let written = self.out.write(bytes)?;
        self.left -= written as u64;
        let sent = &self.out.shared.sent;
        sent.fetch_add(written as u64, Ordering::Relaxed);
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
        let body = move |from: u64, out: &mut dyn Write| {
            let bytes: Vec<u8> = (from as usize..length)
                .map(|i| b'a' + (i % 26) as u8)
                .collect();
            out.write_all(&bytes)
        };
        let address = SocketAddrV4::new(HERE, 0);
        StreamServer::start(
            address,
            receiver,
            length as u64,
            Kind::Stored,
            Box::new(body),
        )
        .unwrap()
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
        assert!(got.ends_with("jkl") && got.len() > 1000);
        assert_eq!(server.sent_bytes(), Some(1000));
    }

    #[test]
    fn serves_any_part_of_the_stream() {
        let server = server(HERE, 1000);
        let part = |range: &str| {
            let path = &server.shared.path;
            let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\nrange: {range}\r\n\r\n");
            let answer = ask(&server, &request);
            let (head, body) = answer.split_once("\r\n\r\n").unwrap();
            assert!(head.contains(&format!("Content-Length: {}", body.len())));
            (head.to_owned(), body.to_owned())
        };
        for (range, answered, body) in [
            ("bytes=26-28", "26-28/1000", "abc"),
            ("bytes=997-", "997-999/1000", "jkl"),
            ("bytes=998-5000", "998-999/1000", "kl"),
            ("bytes=-1", "999-999/1000", "l"),
        ] {
            let before = server.completed();
            let (head, got) = part(range);
            assert!(head.starts_with("HTTP/1.1 206"), "{head}");
            assert!(head.contains(&format!("Content-Range: bytes {answered}")));
            assert_eq!(got, body);
            assert!(before || server.completed() == (range != "bytes=26-28"));
        }
        let (head, _) = part("bytes=1000-");
        assert!(head.starts_with("HTTP/1.1 416") && head.contains("bytes */1000"));
        for ignored in ["bytes=5-2", "bytes=0-1,5-6", "lines=1-2", "bytes=-"] {
            let (head, body) = part(ignored);
            assert!(head.starts_with("HTTP/1.1 200"), "{ignored}: {head}");
            assert_eq!(body.len(), 1000);
        }
    }

    #[test]
    fn a_live_stream_starts_over_whatever_range_is_asked() {
        let body = |from: u64, out: &mut dyn Write| {
            assert_eq!(from, 0);
            out.write_all(b"now")
        };
        let address = SocketAddrV4::new(HERE, 0);
        let server = StreamServer::start(address, HERE, 3, Kind::Live, Box::new(body)).unwrap();
        let path = &server.shared.path;
        let got = ask(
            &server,
            &format!("GET {path} HTTP/1.1\r\nRange: bytes=2-\r\n\r\n"),
        );
        assert!(got.starts_with("HTTP/1.1 200") && got.ends_with("\r\n\r\nnow"));
        assert!(got.contains("Accept-Ranges: none"));
    }

    #[test]
    fn a_body_that_ends_too_soon_is_not_complete() {
        let body = |_, out: &mut dyn Write| out.write_all(b"short");
        let address = SocketAddrV4::new(HERE, 0);
        let server =
            StreamServer::start(address, HERE, 1000, Kind::Stored, Box::new(body)).unwrap();
        let path = &server.shared.path;
        assert!(ask(&server, &format!("GET {path} HTTP/1.1\r\n\r\n")).ends_with("short"));
        assert!(!server.completed());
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
