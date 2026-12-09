use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancellationReason {
    UserRejected,
    UserCanceled,
    NotEnoughSpace,
    UnsupportedType,
    TimedOut,
}

#[derive(Debug, Error)]
pub enum QspError {
    /// Technical protocol failure. The detail is logged, never shown to the user.
    #[error("The other device sent something unexpected. Please try again.")]
    Protocol(String),

    /// A required protobuf field was absent. The field name is logged only.
    #[error("The other device sent something unexpected. Please try again.")]
    MissingField(&'static str),

    #[error("Couldn't set up a secure connection with the other device. Please try again.")]
    Ukey2(String),

    /// The remote peer closed the connection (EOF / goodbye).
    #[error("The other device closed the connection.")]
    PeerClosed,

    /// The target device vanished from discovery or could not be reached.
    #[error("That device is no longer available. Make sure Quick Share is open on it and try again.")]
    DeviceUnavailable,

    /// The peer did not answer in time. The string says what we were waiting for (logged only).
    #[error("The other device took too long to respond. Please try again.")]
    Timeout(&'static str),

    #[error("Transfer canceled: {0:?}")]
    Canceled(CancellationReason),

    #[error("Receiving is currently paused")]
    ReceivingPaused,

    #[error("{}", io_message(.0))]
    Io(#[from] std::io::Error),

    #[error("The other device sent data that could not be understood. Please try again.")]
    Decode(#[from] prost::DecodeError),

    #[error("Could not prepare data to send. Please try again.")]
    Encode(#[from] prost::EncodeError),

    /// Invalid request from our own caller (empty text, unreadable selection, ...).
    #[error("{0}")]
    Invalid(String),

    #[error("USB / ADB error: {0}")]
    Usb(String),
}

fn io_message(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe | NotConnected => {
            "The other device closed the connection.".to_string()
        }
        ConnectionRefused | TimedOut | HostUnreachable | NetworkUnreachable | AddrNotAvailable => {
            "That device is no longer available. Make sure Quick Share is open on it and try again."
                .to_string()
        }
        PermissionDenied => "Permission denied while accessing a file or the network.".to_string(),
        NotFound => "A file could not be found.".to_string(),
        StorageFull => "Not enough free disk space to complete this transfer.".to_string(),
        _ => format!("A file or network error occurred: {e}"),
    }
}

impl QspError {
    /// Full technical description (Debug) for logs.
    pub fn technical(&self) -> String {
        format!("{self:?}")
    }

    pub fn user_message(&self) -> String {
        match self {
            QspError::Canceled(CancellationReason::UserRejected) => {
                "Transfer was declined by the recipient.".to_string()
            }
            QspError::Canceled(CancellationReason::UserCanceled) => {
                "Transfer was canceled.".to_string()
            }
            QspError::Canceled(CancellationReason::NotEnoughSpace) => {
                "Not enough free disk space to complete this transfer.".to_string()
            }
            QspError::Canceled(CancellationReason::UnsupportedType) => {
                "The recipient does not support this attachment type.".to_string()
            }
            QspError::Canceled(CancellationReason::TimedOut) => {
                "The transfer request timed out.".to_string()
            }
            other => other.to_string(),
        }
    }
}

pub type Result<T> = std::result::Result<T, QspError>;
