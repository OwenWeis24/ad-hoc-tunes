//! SSDP search for Sonos players. It reports addresses only; what a device is
//! and what it is called comes from the device itself, in `sonos`.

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
/// How often a waiting search looks at its stop flag.
const TICK: Duration = Duration::from_millis(100);
const MAX_REPLY: usize = 2048;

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

    /// Sends each reply's address as it arrives, repeats included, until the
    /// window closes or `stop` is set. Fails only if no interface could search.
    pub fn run(&self, stop: &AtomicBool, found: &Sender<SocketAddrV4>) -> io::Result<()> {
        let results: Vec<io::Result<()>> = thread::scope(|scope| {
            let searches: Vec<_> = self
                .interfaces
                .iter()
                .map(|&interface| scope.spawn(move || self.run_on(interface, stop, found)))
                .collect();
            searches
                .into_iter()
                .map(|search| {
                    search
                        .join()
                        .unwrap_or_else(|_| Err(io::Error::other("search thread panicked")))
                })
                .collect()
        });
        if results.iter().any(Result::is_ok) {
            return Ok(());
        }
        Err(results
            .into_iter()
            .find_map(Result::err)
            .unwrap_or_else(|| io::Error::other("no active IPv4 network interface")))
    }

    fn run_on(
        &self,
        interface: Ipv4Addr,
        stop: &AtomicBool,
        found: &Sender<SocketAddrV4>,
    ) -> io::Result<()> {
        // Linux sends multicast out of the interface that owns the bound address.
        let socket = match UdpSocket::bind((interface, self.reply_port)) {
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                UdpSocket::bind((interface, 0))?
            }
            other => other?,
        };
        socket.set_multicast_ttl_v4(2)?;
        socket.set_read_timeout(Some(TICK))?;

        let start = Instant::now();
        let mut sends = 0;
        let mut reply = [0; MAX_REPLY];
        while start.elapsed() < self.window && !stop.load(Ordering::Relaxed) {
            if start.elapsed() >= RESEND * sends {
                socket.send_to(SEARCH, self.target)?;
                sends += 1;
            }
            match socket.recv_from(&mut reply) {
                Ok((length, SocketAddr::V4(sender))) => {
                    if let Some(address) = parse_reply(&reply[..length], *sender.ip())
                        && found.send(address).is_err()
                    {
                        break;
                    }
                }
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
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
