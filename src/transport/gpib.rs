//! linux-gpib backend (works with NI GPIB-USB-B/HS and Keysight 82357A/B
//! adapters supported by linux-gpib).  `libgpib.so` is loaded at runtime so
//! the program builds and runs in simulator mode without it.

use super::{InputTerminator, TResult, Transport, TransportError};
use libloading::Library;
use std::os::raw::{c_char, c_int, c_long, c_void};
use std::time::Duration;

// ibsta bits
const ERR: c_int = 0x8000;
const TIMO: c_int = 0x4000;
const END: c_int = 0x2000;
// ibeos flags
const REOS: c_int = 0x0400;
// iberr codes
const EABO: c_int = 6;

type IbDev = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int, c_int) -> c_int;
type IbRw = unsafe extern "C" fn(c_int, *mut c_void, c_long) -> c_int;
type IbWrt = unsafe extern "C" fn(c_int, *const c_void, c_long) -> c_int;
type IbRsp = unsafe extern "C" fn(c_int, *mut c_char) -> c_int;
type IbUd = unsafe extern "C" fn(c_int) -> c_int;
type IbUdInt = unsafe extern "C" fn(c_int, c_int) -> c_int;
type IbGetInt = unsafe extern "C" fn() -> c_int;
type IbGetLong = unsafe extern "C" fn() -> c_long;

struct Api {
    _lib: Library,
    ibdev: IbDev,
    ibrd: IbRw,
    ibwrt: IbWrt,
    ibcmd: IbWrt,
    ibrsp: IbRsp,
    ibclr: IbUd,
    ibloc: IbUd,
    ibtmo: IbUdInt,
    ibeos: IbUdInt,
    ibsre: IbUdInt,
    ibonl: IbUdInt,
    iberr: IbGetInt,
    ibcntl: IbGetLong,
}

impl Api {
    fn load() -> TResult<Api> {
        let names = ["libgpib.so.0", "libgpib.so", "/usr/local/lib/libgpib.so.0"];
        let mut last = String::new();
        for n in names {
            // SAFETY: loading a well-known C library; its initialisers are benign.
            match unsafe { Library::new(n) } {
                Ok(lib) => return Self::bind(lib),
                Err(e) => last = e.to_string(),
            }
        }
        Err(TransportError::Library(format!(
            "cannot load linux-gpib (libgpib.so): {last}. Install linux-gpib or use --sim"
        )))
    }

    fn bind(lib: Library) -> TResult<Api> {
        macro_rules! sym {
            ($name:literal) => {
                // SAFETY: the symbol types match the linux-gpib C prototypes in <gpib/ib.h>.
                *unsafe { lib.get($name) }.map_err(|e| {
                    TransportError::Library(format!(
                        "libgpib: missing symbol {}: {e}",
                        String::from_utf8_lossy($name)
                    ))
                })?
            };
        }
        Ok(Api {
            ibdev: sym!(b"ibdev"),
            ibrd: sym!(b"ibrd"),
            ibwrt: sym!(b"ibwrt"),
            ibcmd: sym!(b"ibcmd"),
            ibrsp: sym!(b"ibrsp"),
            ibclr: sym!(b"ibclr"),
            ibloc: sym!(b"ibloc"),
            ibtmo: sym!(b"ibtmo"),
            ibeos: sym!(b"ibeos"),
            ibsre: sym!(b"ibsre"),
            ibonl: sym!(b"ibonl"),
            iberr: sym!(b"ThreadIberr"),
            ibcntl: sym!(b"ThreadIbcntl"),
            _lib: lib,
        })
    }
}

/// linux-gpib timeout code for at least `d`.
fn timeout_code(d: Duration) -> c_int {
    const TABLE: [(u64, c_int); 17] = [
        (10, 1),
        (30, 2),
        (100, 3),
        (300, 4),
        (1_000, 5),
        (3_000, 6),
        (10_000, 7),
        (30_000, 8),
        (100_000, 9),
        (300_000, 10),
        (1_000_000, 11),
        (3_000_000, 12),
        (10_000_000, 13),
        (30_000_000, 14),
        (100_000_000, 15),
        (300_000_000, 16),
        (1_000_000_000, 17),
    ];
    let us = d.as_micros() as u64;
    TABLE
        .iter()
        .find(|(t, _)| *t >= us)
        .map(|(_, c)| *c)
        .unwrap_or(17)
}

pub(super) fn iberr_text(e: c_int) -> &'static str {
    match e {
        0 => "EDVR system error (is the adapter configured? run gpib_config)",
        1 => "ECIC not controller-in-charge",
        2 => "ENOL no listener on the bus (instrument off / wrong address?)",
        3 => "EADR addressing error",
        4 => "EARG invalid argument",
        5 => "ESAC not system controller",
        6 => "EABO I/O aborted (timeout)",
        7 => "ENEB GPIB board not found",
        8 => "EDMA DMA error",
        10 => "EOIP asynchronous I/O in progress",
        11 => "ECAP capability not supported",
        12 => "EFSO file system error",
        14 => "EBUS bus error",
        15 => "ESTB serial poll queue overflow",
        16 => "ESRQ SRQ stuck",
        20 => "ETAB table problem",
        _ => "unknown GPIB error",
    }
}

pub struct Gpib {
    api: Api,
    board: c_int,
    pad: c_int,
    major: c_int,
    minor: c_int,
    term: InputTerminator,
    eos: Option<u8>,
    cur_tmo: [c_int; 2],
}

impl Gpib {
    pub fn open(board: u32, address: u32, term: InputTerminator) -> TResult<Gpib> {
        if address % 2 == 1 || address > 28 {
            return Err(TransportError::Address(address));
        }
        let api = Api::load()?;
        let board = board as c_int;
        let pad = address as c_int;
        // SAFETY: plain C calls into linux-gpib with valid integer arguments.
        let (major, minor) = unsafe {
            let tmo = 11; // T1s
            let major = (api.ibdev)(board, pad, 0, tmo, 1, REOS | b'\n' as c_int);
            let minor = (api.ibdev)(board, pad + 1, 0, tmo, 1, 0);
            (major, minor)
        };
        if major < 0 || minor < 0 {
            // SAFETY: reading thread-local error state.
            let iberr = unsafe { (api.iberr)() };
            return Err(TransportError::Gpib {
                call: "ibdev",
                iberr,
            });
        }
        Ok(Gpib {
            api,
            board,
            pad,
            major,
            minor,
            term,
            eos: Some(b'\n'),
            cur_tmo: [11, 11],
        })
    }

    fn check(&self, sta: c_int, call: &'static str) -> TResult<c_int> {
        if sta & ERR != 0 {
            // SAFETY: reading thread-local error state.
            let iberr = unsafe { (self.api.iberr)() };
            if sta & TIMO != 0 || iberr == EABO {
                return Err(TransportError::Timeout);
            }
            return Err(TransportError::Gpib { call, iberr });
        }
        Ok(sta)
    }

    fn set_tmo(&mut self, minor: bool, d: Duration) -> TResult<()> {
        let code = timeout_code(d);
        let idx = minor as usize;
        if self.cur_tmo[idx] != code {
            let ud = if minor { self.minor } else { self.major };
            // SAFETY: valid descriptor and timeout code.
            let sta = unsafe { (self.api.ibtmo)(ud, code) };
            self.check(sta, "ibtmo")?;
            self.cur_tmo[idx] = code;
        }
        Ok(())
    }

    fn count(&self) -> usize {
        // SAFETY: reading thread-local count of the last I/O call.
        (unsafe { (self.api.ibcntl)() }).max(0) as usize
    }

    fn read_until_end(&mut self, ud: c_int, max: usize, stop_on_eos: bool) -> TResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut buf = [0u8; 512];
        loop {
            let want = buf.len().min(max - out.len()) as c_long;
            // SAFETY: buf is valid for `want` bytes.
            let sta = unsafe { (self.api.ibrd)(ud, buf.as_mut_ptr().cast(), want) };
            let n = self.count();
            if let Err(e) = self.check(sta, "ibrd") {
                out.extend_from_slice(&buf[..n.min(buf.len())]);
                // A timeout after some data simply ends a raw / unterminated read.
                if matches!(e, TransportError::Timeout) && !out.is_empty() {
                    return Ok(out);
                }
                return Err(e);
            }
            out.extend_from_slice(&buf[..n.min(buf.len())]);
            let eos_hit = stop_on_eos && self.eos.is_some() && out.last().copied() == self.eos;
            if sta & END != 0 || eos_hit || out.len() >= max {
                return Ok(out);
            }
        }
    }
}

impl Drop for Gpib {
    fn drop(&mut self) {
        // SAFETY: taking our own descriptors offline.
        let results = unsafe {
            [
                ("ibloc", (self.api.ibloc)(self.major)),
                ("ibonl major", (self.api.ibonl)(self.major, 0)),
                ("ibonl minor", (self.api.ibonl)(self.minor, 0)),
            ]
        };
        for (call, sta) in results {
            if sta & ERR != 0 {
                // SAFETY: reading thread-local error state.
                let iberr = unsafe { (self.api.iberr)() };
                tracing::error!("closing GPIB: {call}: {}", iberr_text(iberr));
            }
        }
    }
}

impl Transport for Gpib {
    fn describe(&self) -> String {
        format!(
            "GPIB board {} address {} (binary {})",
            self.board,
            self.pad,
            self.pad + 1
        )
    }

    fn write(&mut self, cmd: &str) -> TResult<()> {
        let data = format!("{cmd}{}", self.term.suffix());
        self.set_tmo(false, Duration::from_secs(3))?;
        // SAFETY: data is a valid buffer of the given length.
        let sta =
            unsafe { (self.api.ibwrt)(self.major, data.as_ptr().cast(), data.len() as c_long) };
        self.check(sta, "ibwrt").map(|_| ())
    }

    fn read_line(&mut self, timeout: Duration) -> TResult<String> {
        self.set_tmo(false, timeout)?;
        let bytes = self.read_until_end(self.major, 4096, true)?;
        let s = String::from_utf8_lossy(&bytes);
        Ok(s.trim_end_matches(['\r', '\n', '\0']).to_string())
    }

    fn read_dump(&mut self, len: usize, timeout: Duration) -> TResult<Vec<u8>> {
        self.set_tmo(true, timeout)?;
        let ud = self.minor;
        self.read_until_end(ud, len, false)
    }

    fn serial_poll(&mut self) -> TResult<u8> {
        self.set_tmo(false, Duration::from_secs(1))?;
        let mut b: c_char = 0;
        // SAFETY: b is a valid out-pointer.
        let sta = unsafe { (self.api.ibrsp)(self.major, &mut b) };
        self.check(sta, "ibrsp")?;
        Ok(b as u8)
    }

    fn clear(&mut self) -> TResult<()> {
        // SAFETY: valid descriptor.
        let sta = unsafe { (self.api.ibclr)(self.major) };
        self.check(sta, "ibclr").map(|_| ())
    }

    fn go_to_local(&mut self) -> TResult<()> {
        // SAFETY: valid descriptor.
        let sta = unsafe { (self.api.ibloc)(self.major) };
        self.check(sta, "ibloc").map(|_| ())
    }

    fn local_lockout(&mut self) -> TResult<()> {
        let llo = [0x11u8];
        // SAFETY: one-byte command buffer on the board descriptor.
        let sta = unsafe { (self.api.ibcmd)(self.board, llo.as_ptr().cast(), 1) };
        self.check(sta, "ibcmd(LLO)").map(|_| ())
    }

    fn remote_enable(&mut self, on: bool) -> TResult<()> {
        // SAFETY: board descriptor.
        let sta = unsafe { (self.api.ibsre)(self.board, on as c_int) };
        self.check(sta, "ibsre").map(|_| ())
    }

    fn set_read_eos(&mut self, eos: Option<u8>) -> TResult<()> {
        let flags = eos.map_or(0, |e| REOS | e as c_int);
        // SAFETY: valid descriptor.
        let sta = unsafe { (self.api.ibeos)(self.major, flags) };
        self.check(sta, "ibeos")?;
        self.eos = eos;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_codes() {
        assert_eq!(timeout_code(Duration::from_millis(100)), 9);
        assert_eq!(timeout_code(Duration::from_millis(150)), 10);
        assert_eq!(timeout_code(Duration::from_secs(1)), 11);
        assert_eq!(timeout_code(Duration::from_secs(5)), 13);
    }
}
