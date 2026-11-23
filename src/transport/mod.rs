//! Instrument transports: real GPIB (linux-gpib) and a simulator.

pub mod gpib;
pub mod sim1260;

use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum TransportError {
    Timeout,
    /// A linux-gpib call failed with this `iberr`.
    Gpib {
        call: &'static str,
        iberr: i32,
    },
    /// libgpib could not be loaded or lacks a symbol.
    Library(String),
    /// The major address must be even, 0..28.
    Address(u32),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::Timeout => write!(f, "timeout"),
            TransportError::Gpib { call, iberr } => {
                write!(f, "{call}: {}", gpib::iberr_text(*iberr))
            }
            TransportError::Library(e) => write!(f, "{e}"),
            TransportError::Address(a) => write!(
                f,
                "GPIB address {a} invalid: the major address must be even (0..28); \
                 the minor (binary) address is major+1"
            ),
        }
    }
}

impl std::error::Error for TransportError {}

pub type TResult<T> = Result<T, TransportError>;

/// Command terminator expected by the instrument (rear-panel switches F1/F2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum InputTerminator {
    /// F1=0 F2=0 (factory default)
    Lf,
    /// F1=1 F2=0
    Cr,
    /// F1=0 F2=1
    Semicolon,
    /// F1=1 F2=1 (EOI only)
    Eoi,
}

impl InputTerminator {
    pub fn suffix(self) -> &'static str {
        match self {
            InputTerminator::Lf => "\n",
            InputTerminator::Cr => "\r",
            InputTerminator::Semicolon => ";",
            InputTerminator::Eoi => "",
        }
    }
}

/// Access to the instrument.  All ASCII traffic uses the *major* GPIB
/// address; binary dump records are read from the *minor* (major+1) address.
pub trait Transport: Send {
    fn describe(&self) -> String;
    /// Send one command (terminator is added by the transport).
    fn write(&mut self, cmd: &str) -> TResult<()>;
    /// Read one line of ASCII output (terminator stripped).
    fn read_line(&mut self, timeout: Duration) -> TResult<String>;
    /// Read one binary dump record of `len` bytes from the minor address.
    fn read_dump(&mut self, len: usize, timeout: Duration) -> TResult<Vec<u8>>;
    /// Serial poll: return the status byte.
    fn serial_poll(&mut self) -> TResult<u8>;
    /// Selected device clear.
    fn clear(&mut self) -> TResult<()>;
    /// GPIB "go to local".
    fn go_to_local(&mut self) -> TResult<()>;
    /// Assert Local Lockout (LLO).
    fn local_lockout(&mut self) -> TResult<()>;
    /// Assert / release REN.  Releasing REN cancels local lockout.
    fn remote_enable(&mut self, on: bool) -> TResult<()>;
    /// Character that ends an output line (depends on the instrument's OT
    /// setting). `None` turns end-of-string matching off, so reads end on EOI
    /// or timeout.
    fn set_read_eos(&mut self, eos: Option<u8>) -> TResult<()>;
}
