//! One window per user: it owns the saved session. Another start hands its
//! files to the running window over a local connection and exits.
//!
//! `instance.lock` is locked while the window is open. `instance.port` holds
//! the port on this computer and a secret, so only programs of this user can
//! open files.

use eframe::egui;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const LOCK: &str = "instance.lock";
const PORT: &str = "instance.port";
const TIMEOUT: Duration = Duration::from_secs(1);

pub struct Instance {
    dir: PathBuf,
    /// Locked until dropped
    _lock: File,
    listener: Option<TcpListener>,
    secret: String,
}

pub enum Start {
    First(Instance),
    /// The running window opens the files
    HandedOver,
}

/// Becomes the running window, or gives it `files` (absolute paths) to open.
pub fn start(dir: &Path, files: &[PathBuf]) -> Result<Start, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
    let started = Instant::now();
    loop {
        if let Some(instance) = Instance::acquire(dir)? {
            return Ok(Start::First(instance));
        }
        // It may be starting or closing right now, so try both for a while.
        match hand_over(dir, files) {
            Ok(()) => return Ok(Start::HandedOver),
            Err(e) if started.elapsed() > Duration::from_secs(5) => {
                return Err(format!(
                    "supremeText is already running but does not answer: {e}"
                ));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

impl Instance {
    /// `None` if another window is running.
    pub fn acquire(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join(LOCK);
        let error = |e: std::io::Error| format!("Can't use {}: {e}", path.display());
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(error)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(error(e)),
        }
        let secret = secret();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|l| Ok((l.local_addr()?.port(), l)))
            .and_then(|(port, l)| {
                write_private(&dir.join(PORT), &format!("{port} {secret}"))?;
                Ok(l)
            });
        // Without it only opening files from outside doesn't work.
        if let Err(e) = &listener {
            eprintln!("supremetext: can't listen for other starts: {e}");
        }
        Ok(Some(Self {
            dir: dir.into(),
            _lock: lock,
            listener: listener.ok(),
            secret,
        }))
    }

    /// Files other starts want opened; empty lists only ask for the window.
    pub fn listen(&mut self, ctx: &egui::Context) -> Receiver<Vec<PathBuf>> {
        let (tx, rx) = channel();
        if let Some(listener) = self.listener.take() {
            let (ctx, secret) = (ctx.clone(), self.secret.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    if receive(stream, &secret, &tx) {
                        ctx.request_repaint();
                    }
                }
            });
        }
        rx
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // Before the lock goes: afterwards it could be another window's.
        let _ = std::fs::remove_file(self.dir.join(PORT));
    }
}

/// Random enough: the standard library seeds its hashers from the system.
fn secret() -> String {
    use std::hash::{BuildHasher, RandomState};
    let part = || RandomState::new().hash_one(std::process::id());
    format!("{:016x}{:016x}", part(), part())
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

fn receive(stream: TcpStream, secret: &str, tx: &Sender<Vec<PathBuf>>) -> bool {
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let mut line = String::new();
    let mut reader = BufReader::new((&stream).take(1024 * 1024));
    if reader.read_line(&mut line).is_err() {
        return false;
    }
    let Ok((sent, files)) = serde_json::from_str::<(String, Vec<PathBuf>)>(&line) else {
        return false;
    };
    sent == secret && tx.send(files).is_ok() && (&stream).write_all(b"ok").is_ok()
}

fn hand_over(dir: &Path, files: &[PathBuf]) -> Result<(), String> {
    let text = std::fs::read_to_string(dir.join(PORT)).map_err(|e| e.to_string())?;
    let (port, secret) = text.split_once(' ').ok_or("no port")?;
    let port: u16 = port.parse().map_err(|_| "no port")?;
    let send = || -> std::io::Result<bool> {
        let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        let line = serde_json::to_string(&(secret, files))?;
        stream.write_all(line.as_bytes())?;
        stream.write_all(b"\n")?;
        let mut answer = [0; 2];
        stream.read_exact(&mut answer)?;
        Ok(&answer == b"ok")
    };
    match send() {
        Ok(true) => Ok(()),
        Ok(false) => Err("unexpected answer".into()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_start_hands_over_its_files() {
        let dir = std::env::temp_dir().join(format!("supremetext-instance-{}", std::process::id()));
        let Ok(Start::First(mut first)) = start(&dir, &[]) else {
            panic!("not the first");
        };
        let rx = first.listen(&egui::Context::default());
        let files = vec![PathBuf::from("/tmp/a b.txt")];
        assert!(matches!(start(&dir, &files), Ok(Start::HandedOver)));
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), files);

        // A wrong secret opens nothing.
        let text = std::fs::read_to_string(dir.join(PORT)).unwrap();
        let port = text.split_once(' ').unwrap().0;
        std::fs::write(dir.join(PORT), format!("{port} wrong")).unwrap();
        assert!(hand_over(&dir, &files).is_err());
        assert!(rx.try_recv().is_err());

        drop(first);
        assert!(matches!(start(&dir, &files), Ok(Start::First(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
