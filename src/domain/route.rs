use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Spotify,
    LocalFiles,
    SystemAudio,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LocalDeviceId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConnectId(pub String);

/// UPnP unique device name. Renderers are keyed by this, never by IP address,
/// because DHCP can move a speaker.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Udn(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Local(LocalDeviceId),
    Renderer(Udn),
    SpotifyConnect(ConnectId),
}

/// A source paired with a destination that can actually play it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Route {
    source: Source,
    destination: Destination,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteError {
    ConnectNeedsSpotify,
}

impl fmt::Display for RouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectNeedsSpotify => {
                f.write_str("Spotify Connect devices can only play the Spotify source")
            }
        }
    }
}

impl std::error::Error for RouteError {}

impl Route {
    pub fn new(source: Source, destination: Destination) -> Result<Self, RouteError> {
        match (source, &destination) {
            (Source::LocalFiles | Source::SystemAudio, Destination::SpotifyConnect(_)) => {
                Err(RouteError::ConnectNeedsSpotify)
            }
            _ => Ok(Self {
                source,
                destination,
            }),
        }
    }

    pub fn source(&self) -> Source {
        self.source
    }

    pub fn destination(&self) -> &Destination {
        &self.destination
    }

    /// Connect devices fetch audio themselves, so no samples pass through this
    /// process and a PCM spectrum is impossible.
    pub fn has_local_pcm(&self) -> bool {
        !matches!(self.destination, Destination::SpotifyConnect(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_accepts_only_spotify_and_exposes_no_pcm() {
        let connect = || Destination::SpotifyConnect(ConnectId("c".into()));
        for source in [Source::LocalFiles, Source::SystemAudio] {
            assert_eq!(
                Route::new(source, connect()),
                Err(RouteError::ConnectNeedsSpotify)
            );
        }
        assert!(
            !Route::new(Source::Spotify, connect())
                .unwrap()
                .has_local_pcm()
        );
        let speaker = Destination::Renderer(Udn("u".into()));
        assert!(
            Route::new(Source::Spotify, speaker)
                .unwrap()
                .has_local_pcm()
        );
    }
}
