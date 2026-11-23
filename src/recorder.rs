//! CSV recording of readings and a plain-text session log.

use crate::protocol::fra1260::readings::ParLabels;
use crate::protocol::readings::Reading;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum RecorderError {
    Io { path: PathBuf, source: io::Error },
    Csv { path: PathBuf, source: csv::Error },
}

impl fmt::Display for RecorderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecorderError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            RecorderError::Csv { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for RecorderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RecorderError::Io { source, .. } => Some(source),
            RecorderError::Csv { source, .. } => Some(source),
        }
    }
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> RecorderError + '_ {
    move |source| RecorderError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn csv_err(path: &Path) -> impl FnOnce(csv::Error) -> RecorderError + '_ {
    move |source| RecorderError::Csv {
        path: path.to_path_buf(),
        source,
    }
}

/// Local time formatted with `strftime` syntax.
pub fn local_time(fmt: &str) -> String {
    jiff::ZonedDateTime::now().strftime(fmt).to_string()
}

pub struct Recorder {
    w: csv::Writer<File>,
    /// The file being written.
    pub path: PathBuf,
    /// The path asked for; `path` is this or a numbered variant of it.
    pub base: PathBuf,
    pub count: u64,
}

fn col(name: &str, unit: &str) -> String {
    if unit.is_empty() {
        name.to_string()
    } else {
        format!("{name} [{unit}]")
    }
}

/// `x.csv` -> `x-<n>.csv`.
fn numbered(path: &Path, n: u32) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match path.extension() {
        Some(ext) => format!("{stem}-{n}.{}", ext.to_string_lossy()),
        None => format!("{stem}-{n}"),
    };
    path.with_file_name(name)
}

/// Create `path`, or the first free `<stem>-2.<ext>`, `-3`, ... Never
/// truncates an existing file.
fn create_free(path: &Path) -> Result<(File, PathBuf), RecorderError> {
    for n in 1..10_000 {
        let p = if n == 1 {
            path.to_path_buf()
        } else {
            numbered(path, n)
        };
        match OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(f) => return Ok((f, p)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io_err(&p)(e)),
        }
    }
    Err(io_err(path)(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free numbered file name up to -9999",
    )))
}

impl Recorder {
    /// Start a CSV file at `path`, or at the next free numbered name if
    /// `path` exists. `Recorder::path` says which.
    pub fn create(path: &Path, l: &ParLabels) -> Result<Recorder, RecorderError> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        let (file, actual) = create_free(path)?;
        let mut w = csv::Writer::from_writer(file);
        let p1 = col(&l.p1.0, l.p1.1);
        let p2 = col(&l.p2.0, l.p2.1);
        w.write_record([
            "host_time",
            "elapsed_s",
            &col(&l.var.0, l.var.1),
            &p1,
            &p2,
            "error",
            "limits",
            "gen_ampl",
            "gen_bias",
            "V1_a",
            "V1_b",
            "V2_a",
            "V2_b",
            "I_a",
            "I_b",
        ])
        .map_err(csv_err(&actual))?;
        w.flush().map_err(io_err(&actual))?;
        Ok(Recorder {
            w,
            path: actual,
            base: path.to_path_buf(),
            count: 0,
        })
    }

    pub fn record(&mut self, r: &Reading, elapsed: f64) -> Result<(), RecorderError> {
        let now = local_time("%Y-%m-%dT%H:%M:%S%.3f");
        let mut rec = vec![
            now,
            format!("{elapsed:.3}"),
            r.variable.map(|v| format!("{v:e}")).unwrap_or_default(),
            format!("{:e}", r.par1),
            format!("{:e}", r.par2),
            r.err1.to_string(),
            r.limits.map(|l| l.to_string()).unwrap_or_default(),
        ];
        match r.aux {
            Some(a) => rec.extend(
                [
                    a.amplitude,
                    a.bias,
                    a.v1.0,
                    a.v1.1,
                    a.v2.0,
                    a.v2.1,
                    a.i.0,
                    a.i.1,
                ]
                .iter()
                .map(|v| format!("{v:e}")),
            ),
            None => rec.extend(std::iter::repeat_n(String::new(), 8)),
        }
        self.w.write_record(rec).map_err(csv_err(&self.path))?;
        self.count += 1;
        if self.count.is_multiple_of(20) {
            self.w.flush().map_err(io_err(&self.path))?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<u64, RecorderError> {
        self.w.flush().map_err(io_err(&self.path))?;
        Ok(self.count)
    }
}

/// Write a list of readings (e.g. the instrument history file) to CSV.
/// Returns the path written, which is numbered if `path` exists.
pub fn write_readings(
    path: &Path,
    l: &ParLabels,
    rs: &[Reading],
) -> Result<PathBuf, RecorderError> {
    let mut rec = Recorder::create(path, l)?;
    for (i, r) in rs.iter().enumerate() {
        rec.record(r, i as f64)?;
    }
    let written = rec.path.clone();
    rec.finish()?;
    Ok(written)
}

pub struct SessionLog {
    w: BufWriter<File>,
    pub path: PathBuf,
    /// Set by the first failed write; later writes are not attempted.
    pub failed: bool,
}

impl SessionLog {
    pub fn open(dir: &Path) -> Result<SessionLog, RecorderError> {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        let path = dir.join(format!("session-{}.log", local_time("%Y%m%d-%H%M%S")));
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(io_err(&path))?;
        Ok(SessionLog {
            w: BufWriter::new(f),
            path,
            failed: false,
        })
    }

    /// Append one line. Returns the error of the first write that fails;
    /// after that the log is dead and further lines return `Ok`.
    pub fn line(&mut self, kind: &str, text: &str) -> Result<(), RecorderError> {
        if self.failed {
            return Ok(());
        }
        let now = local_time("%Y-%m-%d %H:%M:%S%.3f");
        writeln!(self.w, "{now} {kind:<5} {text}")
            .and_then(|()| self.w.flush())
            .map_err(|source| {
                self.failed = true;
                RecorderError::Io {
                    path: self.path.clone(),
                    source,
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::fra1260::readings::labels;
    use crate::protocol::state::ShadowState;

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("solartron-rec-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        let l = labels(&ShadowState::defaults());
        let p = dir.join("cell.csv");
        let mut a = Recorder::create(&p, &l).unwrap();
        a.record(&Reading::default(), 0.0).unwrap();
        assert_eq!(a.finish().unwrap(), 1);
        let b = Recorder::create(&p, &l).unwrap();
        assert_eq!(b.path, dir.join("cell-2.csv"));
        assert_eq!(b.base, p);
        let c = write_readings(&p, &l, &[Reading::default()]).unwrap();
        assert_eq!(c, dir.join("cell-3.csv"));
        // the first file still has its row
        assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 2);
    }
}
