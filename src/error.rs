use std::{fmt, io};

pub type Result<T> = std::result::Result<T, Error>;

/// Error of the IO layer
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The interface device (e.g., FTDI chip) cannot be opened.
    Open(io::Error),
    /// Communication with the interface device failed (e.g., the USB cable was unplugged).
    Bus(io::Error),
    /// SPI communication succeeded, but TCAN455x did not reply its device ID.
    UnexpectedDevice(String),
    /// A step of the initialization sequence failed.
    Setup { step: &'static str, source: Box<Error> },
    /// TCAN455x did not become the expected state in time.
    Timeout(&'static str),
    /// No room in the Tx FIFO. Frames are not going out to the CAN bus (e.g., no other node on the bus).
    TxFifoFull,
    /// An argument is out of range.
    InvalidArgument(&'static str),
}

impl Error {
    /// Whether the interface device itself is unavailable.
    /// Retrying is meaningless in this case; the device should be opened again.
    pub fn is_disconnected(&self) -> bool {
        match self {
            Self::Open(_) | Self::Bus(_) => true,
            Self::Setup { source, .. } => source.is_disconnected(),
            _ => false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(e) => write!(f, "cannot open the interface device: {e}"),
            Self::Bus(e) => write!(f, "communication with the interface device failed: {e}"),
            Self::UnexpectedDevice(id) => write!(f, "TCAN455x not found (device ID: {id:?})"),
            Self::Setup { step, source } => write!(f, "TCAN455x setup failed at \"{step}\": {source}"),
            Self::Timeout(what) => write!(f, "timed out: {what}"),
            Self::TxFifoFull => write!(f, "Tx FIFO is full: frames are not transmitted to the CAN bus"),
            Self::InvalidArgument(what) => write!(f, "invalid argument: {what}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Open(e) | Self::Bus(e) => Some(e),
            Self::Setup { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}
