//! A simulated Sonos player: SSDP replies, SOAP control and a real HTTP pull.
#![allow(dead_code)] // Each test program uses only a part of it.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behaviour {
    Normal,
    /// Accepts the URL and claims to play it, but never connects.
    NeverFetches,
    /// Fetches the audio but stays stopped, as with an unsupported format.
    FetchesWithoutPlaying,
    /// Reads part of the audio, then stops.
    StopsEarly,
    /// Someone starts other music right after our Play.
    PlaysSomethingElse,
    RefusesUri,
    /// Plays at eight times normal speed, reading as it goes, and can pause.
    Music,
    /// Like `Music`, but closes the connection when paused and asks for the
    /// rest of the stream when resumed.
    MusicReconnects,
    /// Like `Music`, but refuses to pause.
    MusicCannotPause,
    /// Plays in real time, but only after `PUNCTUAL_DELAY`.
    Punctual,
}

pub const PUNCTUAL_DELAY: Duration = Duration::from_millis(700);

/// The `Music` behaviours expect 44.1 kHz.
const BYTES_PER_SECOND: usize = 44_100 * 4;

pub struct State {
    pub uri: String,
    pub transport: &'static str,
    pub pulled: Vec<u8>,
    pub actions: Vec<String>,
    /// For the `Music` behaviours: what was received from each URL in turn.
    pub streams: Vec<Vec<u8>>,
    /// The `Range` header of every request.
    pub ranges: Vec<Option<String>>,
    pub volume: i32,
    /// When `Punctual` began to play.
    pub began: Option<Instant>,
    /// Answers questions about the position, but without one.
    pub hides_position: bool,
}

pub struct Mock {
    pub address: SocketAddrV4,
    pub state: Arc<Mutex<State>>,
}

impl Mock {
    /// `topology` turns the mock's own address into its ZoneGroupState.
    pub fn start(behaviour: Behaviour, topology: impl FnOnce(SocketAddrV4) -> String) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr().unwrap().port());
        let topology = topology(address);
        let state = Arc::new(Mutex::new(State {
            uri: "x-rincon-queue:before".into(),
            transport: "STOPPED",
            pulled: Vec::new(),
            actions: Vec::new(),
            streams: Vec::new(),
            ranges: Vec::new(),
            volume: 20,
            began: None,
            hides_position: false,
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for connection in listener.incoming() {
                answer(connection.unwrap(), behaviour, &topology, &shared);
            }
        });
        Self { address, state }
    }

    pub fn actions(&self) -> Vec<String> {
        self.state.lock().unwrap().actions.clone()
    }
}

pub fn member(uuid: &str, room: &str, address: SocketAddrV4, extra: &str) -> String {
    format!(
        r#"<ZoneGroupMember UUID="{uuid}" ZoneName="{room}" Location="http://{address}/xml/device_description.xml" {extra}/>"#
    )
}

pub fn group(coordinator: &str, members: &str) -> String {
    format!(
        r#"<ZoneGroupState><ZoneGroups><ZoneGroup Coordinator="{coordinator}" ID="{coordinator}:1">{members}</ZoneGroup></ZoneGroups></ZoneGroupState>"#
    )
}

/// Answers every search with the given replies, in order.
pub fn ssdp(replies: Vec<Vec<u8>>) -> SocketAddrV4 {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = socket.local_addr().unwrap().port();
    thread::spawn(move || {
        let mut request = [0; 1024];
        while let Ok((length, from)) = socket.recv_from(&mut request) {
            assert!(request[..length].starts_with(b"M-SEARCH * HTTP/1.1\r\n"));
            for reply in &replies {
                socket.send_to(reply, from).unwrap();
            }
        }
    });
    SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
}

pub fn ssdp_reply(address: SocketAddrV4) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age = 1800\r\nEXT:\r\n\
         LOCATION: http://{address}/xml/device_description.xml\r\n\
         ST: urn:schemas-upnp-org:device:ZonePlayer:1\r\n\
         USN: uuid:RINCON_1::urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n"
    )
    .into_bytes()
}

fn answer(mut socket: TcpStream, behaviour: Behaviour, topology: &str, shared: &Arc<Mutex<State>>) {
    let Some(request) = read_request(&mut socket) else {
        return;
    };
    let action = between(&request, "#", "\"").unwrap();
    let mut state = shared.lock().unwrap();
    let body = match action {
        "GetZoneGroupState" => element("ZoneGroupState", &escape(topology)),
        "SetAVTransportURI" if behaviour == Behaviour::RefusesUri => {
            state.actions.push(action.into());
            return respond(&mut socket, "500 Error", "<errorCode>714</errorCode>");
        }
        "SetAVTransportURI" => {
            state.streams.push(Vec::new());
            state.uri = between(&request, "<CurrentURI>", "</CurrentURI>")
                .unwrap()
                .into();
            String::new()
        }
        "Pause" if behaviour == Behaviour::MusicCannotPause => {
            state.actions.push(action.into());
            return respond(&mut socket, "500 Error", "<errorCode>701</errorCode>");
        }
        "Pause" => {
            state.transport = "PAUSED_PLAYBACK";
            String::new()
        }
        "Play" if state.transport == "PAUSED_PLAYBACK" => {
            state.transport = "PLAYING";
            String::new()
        }
        "Play" => {
            let (uri, shared) = (state.uri.clone(), Arc::clone(shared));
            state.transport = "TRANSITIONING";
            state.began = None;
            match behaviour {
                Behaviour::NeverFetches => state.transport = "PLAYING",
                Behaviour::PlaysSomethingElse => {
                    state.uri = "x-sonos-spotify:other".into();
                    state.transport = "PLAYING";
                }
                Behaviour::Music | Behaviour::MusicReconnects | Behaviour::MusicCannotPause => {
                    let reconnect = behaviour == Behaviour::MusicReconnects;
                    thread::spawn(move || play_music(&uri, reconnect, &shared));
                }
                Behaviour::Punctual => {
                    thread::spawn(move || play_punctually(&uri, &shared));
                }
                _ => drop(thread::spawn(move || play(&uri, behaviour, &shared))),
            }
            String::new()
        }
        "Stop" => {
            state.transport = "STOPPED";
            String::new()
        }
        "SnapshotGroupVolume" => String::new(),
        "GetGroupVolume" => element("CurrentVolume", &state.volume.to_string()),
        "SetRelativeGroupVolume" => {
            let by: i32 = between(&request, "<Adjustment>", "</Adjustment>")
                .unwrap()
                .parse()
                .unwrap();
            state.volume = (state.volume + by).clamp(0, 100);
            element("NewVolume", &state.volume.to_string())
        }
        "GetMediaInfo" => element("CurrentURI", &state.uri),
        "GetPositionInfo" if state.hides_position => element("RelTime", "NOT_IMPLEMENTED"),
        "GetPositionInfo" => {
            let received = state.streams.last().map_or(0, Vec::len);
            let seconds = match state.began {
                Some(began) => began.elapsed().as_secs() as usize,
                None => received.saturating_sub(44) / BYTES_PER_SECOND,
            };
            element(
                "RelTime",
                &format!("0:{:02}:{:02}", seconds / 60, seconds % 60),
            )
        }
        "GetTransportInfo" => element("CurrentTransportState", state.transport),
        other => panic!("unexpected action {other}"),
    };
    if !action.starts_with("Get") {
        state.actions.push(action.into());
    }
    drop(state);
    respond(&mut socket, "200 OK", &body);
}

fn play(uri: &str, behaviour: Behaviour, shared: &Mutex<State>) {
    let (host, path) = uri
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut socket = TcpStream::connect(host).unwrap();
    write!(socket, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut response = Vec::new();
    if behaviour == Behaviour::StopsEarly {
        let mut part = [0; 4096];
        socket.read_exact(&mut part).unwrap();
        shared.lock().unwrap().transport = "PLAYING";
        thread::sleep(Duration::from_millis(1200));
        shared.lock().unwrap().transport = "STOPPED";
        return;
    }
    socket.read_to_end(&mut response).unwrap();
    let body = response
        .windows(4)
        .position(|end| end == b"\r\n\r\n")
        .unwrap()
        + 4;
    shared.lock().unwrap().pulled = response.split_off(body);
    if behaviour == Behaviour::Normal {
        shared.lock().unwrap().transport = "PLAYING";
        thread::sleep(Duration::from_millis(1200));
    }
    shared.lock().unwrap().transport = "STOPPED";
}

fn play_music(uri: &str, reconnect: bool, shared: &Mutex<State>) {
    let tick = Duration::from_millis(10);
    let mut connection = None;
    loop {
        thread::sleep(tick);
        let mut state = shared.lock().unwrap();
        if state.uri != uri || state.transport == "STOPPED" {
            return;
        }
        if state.transport == "PAUSED_PLAYBACK" {
            if reconnect {
                connection = None;
            }
            continue;
        }
        let received = state.streams.last().unwrap().len();
        let mut socket = connection.take().unwrap_or_else(|| {
            let range = (received > 0).then(|| format!("bytes={received}-"));
            state.ranges.push(range.clone());
            open(uri, range)
        });
        let mut block = vec![0; BYTES_PER_SECOND * 8 / 100];
        let read = socket.read(&mut block).unwrap_or(0);
        if read == 0 {
            state.transport = "STOPPED";
            return;
        }
        state.streams.last_mut().unwrap().extend(&block[..read]);
        state.transport = "PLAYING";
        connection = Some(socket);
    }
}

fn play_punctually(uri: &str, shared: &Mutex<State>) {
    let told = Instant::now();
    let mut socket = open(uri, None);
    thread::sleep(PUNCTUAL_DELAY.saturating_sub(told.elapsed()));
    {
        let mut state = shared.lock().unwrap();
        if state.uri != uri || state.transport == "STOPPED" {
            return;
        }
        state.began = Some(Instant::now());
        state.transport = "PLAYING";
    }
    // Takes what comes. Only the clock counts here.
    let mut block = [0; 65_536];
    while socket.read(&mut block).is_ok_and(|read| read > 0) {
        thread::sleep(Duration::from_millis(5));
    }
}

/// Requests a stream and reads up to the start of its body.
fn open(uri: &str, range: Option<String>) -> TcpStream {
    let (host, path) = uri
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut socket = TcpStream::connect(host).unwrap();
    let range = range.map_or(String::new(), |range| format!("Range: {range}\r\n"));
    write!(
        socket,
        "GET /{path} HTTP/1.1\r\nHost: {host}\r\n{range}\r\n"
    )
    .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        socket.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let expected = if range.is_empty() { "200" } else { "206" };
    assert!(
        String::from_utf8(head)
            .unwrap()
            .starts_with(&format!("HTTP/1.1 {expected}"))
    );
    socket
}

fn read_request(socket: &mut TcpStream) -> Option<String> {
    let mut request = Vec::new();
    let mut block = [0; 4096];
    while !request.ends_with(b"</s:Envelope>") {
        let read = socket.read(&mut block).ok().filter(|read| *read > 0)?;
        request.extend_from_slice(&block[..read]);
    }
    String::from_utf8(request).ok()
}

fn respond(socket: &mut TcpStream, status: &str, body: &str) {
    let xml = format!("<s:Envelope xmlns:s=\"s\"><s:Body>{body}</s:Body></s:Envelope>");
    let _ = write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}",
        xml.len()
    );
}

fn element(name: &str, text: &str) -> String {
    format!("<{name}>{text}</{name}>")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    text.split_once(start)?
        .1
        .split_once(end)
        .map(|(inside, _)| inside)
}
