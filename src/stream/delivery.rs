/// Transport state as reported by the receiver itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportState {
    Playing,
    Paused,
    Stopped,
    Transitioning,
}

/// Independent observations about one network stream. They arrive in any order:
/// a receiver may open the HTTP connection before it answers the Play action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RendererEvidence {
    pub uri_accepted: bool,
    /// `None` until the receiver opens the stream; then the bytes sent to it.
    /// These can run ahead of what it has read by the socket's send buffer.
    pub pulled_bytes: Option<u64>,
    pub transport: Option<TransportState>,
}

/// What the evidence supports. No variant claims audible sound, because nothing
/// on the network can prove it. Ordered from weakest to strongest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Delivery {
    Offered,
    AcceptedButNotFetched,
    ConnectedWithoutData,
    Flowing,
    FlowingAndReportedPlaying,
}

impl RendererEvidence {
    pub fn delivery(self) -> Delivery {
        match (self.pulled_bytes, self.transport) {
            (None, _) if self.uri_accepted => Delivery::AcceptedButNotFetched,
            (None, _) => Delivery::Offered,
            (Some(0), _) => Delivery::ConnectedWithoutData,
            (Some(_), Some(TransportState::Playing)) => Delivery::FlowingAndReportedPlaying,
            (Some(_), _) => Delivery::Flowing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_uri_without_a_pull_is_never_flowing() {
        for transport in [None, Some(TransportState::Playing)] {
            let evidence = RendererEvidence {
                uri_accepted: true,
                pulled_bytes: None,
                transport,
            };
            assert_eq!(evidence.delivery(), Delivery::AcceptedButNotFetched);
        }
    }

    #[test]
    fn an_open_connection_is_not_enough() {
        let evidence = RendererEvidence {
            uri_accepted: true,
            pulled_bytes: Some(0),
            transport: Some(TransportState::Playing),
        };
        assert_eq!(evidence.delivery(), Delivery::ConnectedWithoutData);
    }

    #[test]
    fn bytes_and_reported_state_are_separate_claims() {
        let flowing = RendererEvidence {
            uri_accepted: true,
            pulled_bytes: Some(1),
            transport: None,
        };
        assert_eq!(flowing.delivery(), Delivery::Flowing);
        let playing = RendererEvidence {
            transport: Some(TransportState::Playing),
            ..flowing
        };
        assert_eq!(playing.delivery(), Delivery::FlowingAndReportedPlaying);
    }
}
