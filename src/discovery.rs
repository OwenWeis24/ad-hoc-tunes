//! SSDP search for Sonos players. It reports addresses only; what a device is
//! and what it is called comes from the device itself, in `sonos`.

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

pub const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);

const SEARCH: &[u8] = b"M-SEARCH * HTTP/1.1\r\n\
    HOST: 239.255.255.250:1900\r\n\
    MAN: \"ssdp:discover\"\r\n\
    MX: 1\r\n\
    ST: urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n";
const RESEND: Duration = Duration::from_secs(1);
/// The second request comes sooner, because Wi-Fi often loses the first one.
const SECOND: Duration = Duration::from_millis(300);
/// How often a waiting search looks at its stop flag.
const TICK: Duration = Duration::from_millis(100);
const MAX_REPLY: usize = 2048;
/// The error of Windows for a packet longer than that.
const WSAEMSGSIZE: i32 = 10040;

#[derive(Clone, Debug)]
pub struct Search {
    /// Local addresses to search from, one per network.
    pub interfaces: Vec<Ipv4Addr>,
    pub target: SocketAddrV4,
    /// Replies come back to this UDP port, so that a firewall can allow it. If
    /// the port is taken, any free port is used.
    pub reply_port: u16,
    pub window: Duration,
}

impl Search {
    /// The usual search, on every active non-loopback IPv4 interface.
    pub fn everywhere(reply_port: u16) -> io::Result<Self> {
        let interfaces = if_addrs::get_if_addrs()?
            .into_iter()
            .filter(|interface| interface.is_oper_up() && !interface.is_loopback())
            .filter_map(|interface| match interface.ip() {
                std::net::IpAddr::V4(ip) => Some(ip),
                std::net::IpAddr::V6(_) => None,
            })
            .collect();
        Ok(Self {
            interfaces,
            target: SSDP,
            reply_port,
            window: Duration::from_secs(4),
        })
    }

    /// Sends each player's address as it replies, repeats included, until the
    /// window closes or `stop` is set. Returns what happened on each interface.
    pub fn run(&self, stop: &AtomicBool, found: &Sender<SocketAddrV4>) -> Vec<Attempt> {
        thread::scope(|scope| {
            let searches: Vec<_> = self
                .interfaces
                .iter()
                .map(|&interface| {
                    scope.spawn(move || {
                        let mut attempt = Attempt::new(interface);
                        attempt.error = self.run_on(&mut attempt, stop, found).err();
                        attempt
                    })
                })
                .collect();
            searches
                .into_iter()
                .zip(&self.interfaces)
                .map(|(search, &interface)| {
                    search.join().unwrap_or_else(|_| Attempt {
                        error: Some(io::Error::other("search thread panicked")),
                        ..Attempt::new(interface)
                    })
                })
                .collect()
        })
    }

    fn run_on(
        &self,
        attempt: &mut Attempt,
        stop: &AtomicBool,
        found: &Sender<SocketAddrV4>,
    ) -> io::Result<()> {
        let socket = match UdpSocket::bind((attempt.interface, self.reply_port)) {
            // Windows refuses ports that it keeps for its virtual machines.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) =>
            {
                UdpSocket::bind((attempt.interface, 0))?
            }
            other => other?,
        };
        // Linux does so by itself, for the interface that owns the bound address.
        socket2::SockRef::from(&socket).set_multicast_if_v4(&attempt.interface)?;
        attempt.reply_port = socket.local_addr()?.port();
        socket.set_multicast_ttl_v4(2)?;
        socket.set_read_timeout(Some(TICK))?;

        let start = Instant::now();
        let mut reply = [0; MAX_REPLY];
        while start.elapsed() < self.window && !stop.load(Ordering::Relaxed) {
            let due = match attempt.sent {
                1 => SECOND,
                sent => RESEND * sent.saturating_sub(1),
            };
            if start.elapsed() >= due {
                socket.send_to(SEARCH, self.target)?;
                attempt.sent += 1;
            }
            match socket.recv_from(&mut reply) {
                Ok((length, sender)) => {
                    let address = match sender {
                        SocketAddr::V4(sender) => parse_reply(&reply[..length], *sender.ip()),
                        SocketAddr::V6(_) => None,
                    };
                    match address {
                        Some(address) => {
                            attempt.replies += 1;
                            if found.send(address).is_err() {
                                break;
                            }
                        }
                        None => attempt.ignored += 1,
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                            // How Windows says that nobody listens where we sent to.
                            | io::ErrorKind::ConnectionReset
                    ) => {}
                // Windows reports a packet that is too long. Others cut it off.
                Err(error) if cfg!(windows) && error.raw_os_error() == Some(WSAEMSGSIZE) => {
                    attempt.ignored += 1;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// What one interface did during a search, so that an empty result can be
/// explained.
#[derive(Debug)]
pub struct Attempt {
    pub interface: Ipv4Addr,
    pub reply_port: u16,
    pub sent: u32,
    pub replies: u32,
    /// Packets that were not a player announcing itself.
    pub ignored: u32,
    pub error: Option<io::Error>,
}

impl Attempt {
    fn new(interface: Ipv4Addr) -> Self {
        Self {
            interface,
            reply_port: 0,
            sent: 0,
            replies: 0,
            ignored: 0,
            error: None,
        }
    }
}

impl fmt::Display for Attempt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "from {}: {} requests sent, {} replies on UDP port {}",
            self.interface, self.sent, self.replies, self.reply_port
        )?;
        if self.ignored > 0 {
            write!(f, ", {} unrelated packets ignored", self.ignored)?;
        }
        match &self.error {
            Some(error) => write!(f, "; failed: {error}"),
            None => Ok(()),
        }
    }
}

/// A device may only announce itself: a reply that points at another host is
/// ignored, so a stranger cannot aim our requests at third parties.
fn parse_reply(reply: &[u8], sender: Ipv4Addr) -> Option<SocketAddrV4> {
    let reply = std::str::from_utf8(reply).ok()?;
    let mut lines = reply.lines();
    if !lines.next()?.starts_with("HTTP/1.1 200") {
        return None;
    }
    let headers: Vec<_> = lines.filter_map(|line| line.split_once(':')).collect();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
    };
    if !header("ST")?.contains(":ZonePlayer:") {
        return None;
    }
    http_address(header("LOCATION")?).filter(|address| *address.ip() == sender)
}

/// The address in a `http://a.b.c.d:port/...` URL.
pub(crate) fn http_address(url: &str) -> Option<SocketAddrV4> {
    url.strip_prefix("http://")?.split('/').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENDER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 202);

    fn reply(status: &str, st: &str, location: &str) -> Option<SocketAddrV4> {
        let text = format!(
            "HTTP/1.1 {status}\r\nCACHE-CONTROL: max-age = 1800\r\nEXT:\r\nLocation: {location}\r\nST: {st}\r\n\r\n"
        );
        parse_reply(text.as_bytes(), SENDER)
    }

    #[test]
    fn accepts_only_players_that_announce_themselves() {
        const PLAYER: &str = "urn:schemas-upnp-org:device:ZonePlayer:1";
        const HERE: &str = "http://192.0.2.202:1400/xml/device_description.xml";
        assert_eq!(
            reply("200 OK", PLAYER, HERE),
            Some(SocketAddrV4::new(SENDER, 1400))
        );
        assert_eq!(reply("404 No", PLAYER, HERE), None);
        assert_eq!(reply("200 OK", "upnp:rootdevice", HERE), None);
        for elsewhere in [
            "http://192.0.2.9:1400/",
            "https://192.0.2.202:1400/",
            "http://192.0.2.202:1400@example.com/",
            "http://example.com/",
            "",
        ] {
            assert_eq!(reply("200 OK", PLAYER, elsewhere), None, "{elsewhere}");
        }
        assert_eq!(parse_reply(&[0xff; 40], SENDER), None);
        assert_eq!(parse_reply(b"", SENDER), None);
    }
}
