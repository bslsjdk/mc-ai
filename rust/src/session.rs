//! Ordered protocol-phase state for the vanilla 1.21.1 client.
//!
//! Vanilla changes inbound and outbound protocol listeners separately. The
//! caller performs the corresponding packet write between these transitions;
//! keeping them separate prevents packets from being encoded with a future
//! phase before the transition acknowledgement has been sent.

use thiserror::Error;

use crate::protocol::schema::ProtocolState;

/// The next state selected by the Handshake packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeIntent {
    Status,
    Login,
}

/// A write that the session actor must perform between direction transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAction {
    /// Sent after Login Success, before switching the outbound codec to Configuration.
    EnterConfiguration,
    /// Sent after the server's Configuration Ready packet, before outbound Play.
    AcknowledgeConfigurationReady,
    /// Sent after the server requests Play -> Configuration reconfiguration.
    AcknowledgeReconfiguration,
}

/// Invalid or out-of-order protocol transition.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SessionError {
    #[error("invalid protocol transition {operation}: inbound={inbound:?}, outbound={outbound:?}")]
    InvalidTransition {
        operation: &'static str,
        inbound: ProtocolState,
        outbound: ProtocolState,
    },
    #[error("protocol session is closed")]
    Closed,
}

/// Protocol phase tracker for one TCP connection.
///
/// This type intentionally does not own the socket. A single session actor
/// should own both this state and the TcpTransport, so receiving a transition
/// packet, writing its acknowledgement, and changing the codec are ordered.
#[derive(Debug, Clone)]
pub struct ProtocolSession {
    inbound: ProtocolState,
    outbound: ProtocolState,
    closed: bool,
}

impl Default for ProtocolSession {
    fn default() -> Self {
        Self::new()
    }
}

impl ProtocolSession {
    pub const fn new() -> Self {
        Self {
            inbound: ProtocolState::Handshaking,
            outbound: ProtocolState::Handshaking,
            closed: false,
        }
    }

    #[inline]
    pub const fn inbound_state(&self) -> ProtocolState {
        self.inbound
    }

    #[inline]
    pub const fn outbound_state(&self) -> ProtocolState {
        self.outbound
    }

    #[inline]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    /// Apply the state selected by the Handshake intent.
    pub fn begin_handshake(&mut self, intent: HandshakeIntent) -> Result<(), SessionError> {
        self.ensure_open()?;
        self.expect(
            "handshake intent",
            ProtocolState::Handshaking,
            ProtocolState::Handshaking,
        )?;
        let target = match intent {
            HandshakeIntent::Status => ProtocolState::Status,
            HandshakeIntent::Login => ProtocolState::Login,
        };
        self.inbound = target;
        self.outbound = target;
        Ok(())
    }

    /// Login Success changes inbound to Configuration first. The caller must
    /// send Enter Configuration before calling configuration_outbound_ready.
    pub fn on_login_success(&mut self) -> Result<SessionAction, SessionError> {
        self.ensure_open()?;
        self.expect("login success", ProtocolState::Login, ProtocolState::Login)?;
        self.inbound = ProtocolState::Configuration;
        Ok(SessionAction::EnterConfiguration)
    }

    /// Complete the outbound half of the Login -> Configuration transition.
    pub fn configuration_outbound_ready(&mut self) -> Result<(), SessionError> {
        self.ensure_open()?;
        self.expect(
            "enter configuration sent",
            ProtocolState::Configuration,
            ProtocolState::Login,
        )?;
        self.outbound = ProtocolState::Configuration;
        Ok(())
    }

    /// The Configuration Ready packet changes inbound to Play. The caller
    /// must send the Ready acknowledgement before enabling outbound Play.
    pub fn on_configuration_ready(&mut self) -> Result<SessionAction, SessionError> {
        self.ensure_open()?;
        self.expect(
            "configuration ready",
            ProtocolState::Configuration,
            ProtocolState::Configuration,
        )?;
        self.inbound = ProtocolState::Play;
        Ok(SessionAction::AcknowledgeConfigurationReady)
    }

    /// Complete the outbound half of Configuration -> Play after the
    /// Ready acknowledgement has been written.
    pub fn play_outbound_ready(&mut self) -> Result<(), SessionError> {
        self.ensure_open()?;
        self.expect(
            "configuration ready acknowledgement sent",
            ProtocolState::Play,
            ProtocolState::Configuration,
        )?;
        self.outbound = ProtocolState::Play;
        Ok(())
    }

    /// The Play listener received Enter Reconfiguration. Vanilla switches
    /// inbound first, sends Acknowledge Reconfiguration, then switches outbound.
    pub fn on_enter_reconfiguration(&mut self) -> Result<SessionAction, SessionError> {
        self.ensure_open()?;
        self.expect(
            "enter reconfiguration",
            ProtocolState::Play,
            ProtocolState::Play,
        )?;
        self.inbound = ProtocolState::Configuration;
        Ok(SessionAction::AcknowledgeReconfiguration)
    }

    /// Complete Play -> Configuration after the acknowledgement was written.
    pub fn reconfiguration_outbound_ready(&mut self) -> Result<(), SessionError> {
        self.ensure_open()?;
        self.expect(
            "reconfiguration acknowledgement sent",
            ProtocolState::Configuration,
            ProtocolState::Play,
        )?;
        self.outbound = ProtocolState::Configuration;
        Ok(())
    }

    /// Mark the session closed. No further state transition is valid.
    pub fn close(&mut self) {
        self.closed = true;
    }

    fn ensure_open(&self) -> Result<(), SessionError> {
        if self.closed {
            Err(SessionError::Closed)
        } else {
            Ok(())
        }
    }

    fn expect(
        &self,
        operation: &'static str,
        inbound: ProtocolState,
        outbound: ProtocolState,
    ) -> Result<(), SessionError> {
        if self.inbound == inbound && self.outbound == outbound {
            Ok(())
        } else {
            Err(SessionError::InvalidTransition {
                operation,
                inbound: self.inbound,
                outbound: self.outbound,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HandshakeIntent, ProtocolSession, SessionAction, SessionError};
    use crate::protocol::schema::ProtocolState;

    #[test]
    fn login_configuration_play_sequence_matches_vanilla_order() {
        let mut session = ProtocolSession::new();
        assert_eq!(session.inbound_state(), ProtocolState::Handshaking);
        assert_eq!(session.outbound_state(), ProtocolState::Handshaking);

        session.begin_handshake(HandshakeIntent::Login).unwrap();
        assert_eq!(session.inbound_state(), ProtocolState::Login);
        assert_eq!(session.outbound_state(), ProtocolState::Login);

        assert_eq!(
            session.on_login_success().unwrap(),
            SessionAction::EnterConfiguration
        );
        assert_eq!(session.inbound_state(), ProtocolState::Configuration);
        assert_eq!(session.outbound_state(), ProtocolState::Login);
        session.configuration_outbound_ready().unwrap();

        assert_eq!(
            session.on_configuration_ready().unwrap(),
            SessionAction::AcknowledgeConfigurationReady
        );
        assert_eq!(session.inbound_state(), ProtocolState::Play);
        assert_eq!(session.outbound_state(), ProtocolState::Configuration);
        session.play_outbound_ready().unwrap();
        assert_eq!(session.inbound_state(), ProtocolState::Play);
        assert_eq!(session.outbound_state(), ProtocolState::Play);
    }

    #[test]
    fn reconfiguration_switches_directions_around_acknowledgement() {
        let mut session = ProtocolSession::new();
        session.begin_handshake(HandshakeIntent::Login).unwrap();
        session.on_login_success().unwrap();
        session.configuration_outbound_ready().unwrap();
        session.on_configuration_ready().unwrap();
        session.play_outbound_ready().unwrap();

        assert_eq!(
            session.on_enter_reconfiguration().unwrap(),
            SessionAction::AcknowledgeReconfiguration
        );
        assert_eq!(session.inbound_state(), ProtocolState::Configuration);
        assert_eq!(session.outbound_state(), ProtocolState::Play);
        session.reconfiguration_outbound_ready().unwrap();
        assert_eq!(session.inbound_state(), ProtocolState::Configuration);
        assert_eq!(session.outbound_state(), ProtocolState::Configuration);
    }

    #[test]
    fn rejects_out_of_order_transitions() {
        let mut session = ProtocolSession::new();
        assert!(matches!(
            session.on_configuration_ready(),
            Err(SessionError::InvalidTransition { .. })
        ));
        session.begin_handshake(HandshakeIntent::Status).unwrap();
        assert!(matches!(
            session.on_login_success(),
            Err(SessionError::InvalidTransition { .. })
        ));
    }

    #[test]
    fn closed_session_rejects_transitions() {
        let mut session = ProtocolSession::new();
        session.close();
        assert_eq!(
            session.begin_handshake(HandshakeIntent::Login),
            Err(SessionError::Closed)
        );
    }
}
