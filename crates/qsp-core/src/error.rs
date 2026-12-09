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
    #[error("Protocol error: {0}")]
    Protocol(String),

    #[error("Missing required protocol field: {0}")]
    MissingField(&'static str),

    #[error("Security handshake (UKEY2) failed: {0}")]
    Ukey2(String),

    #[error("Transfer canceled: {0:?}")]
    Canceled(CancellationReason),

    #[error("Receiving is currently paused")]
    ReceivingPaused,

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Protobuf decode error: {0}")]
    Decode(#[from] prost::DecodeError),

    #[error("Protobuf encode error: {0}")]
    Encode(#[from] prost::EncodeError),

    #[error("USB / ADB error: {0}")]
    Usb(String),
}

impl QspError {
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
