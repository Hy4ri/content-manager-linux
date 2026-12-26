//! Single-instance URI forwarding so clicking an `acmanager://` link while
//! `cm-rs` is already running navigates the open window instead of starting a
//! second instance.

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    const MAX_URI_BYTES: u64 = 8 * 1024;
    const IO_TIMEOUT: Duration = Duration::from_secs(1);

    pub struct Listener {
        path: PathBuf,
        pub rx: Receiver<String>,
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    fn socket_dir() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())?;
        Some(base.join("cm-rs"))
    }

    fn socket_path() -> Option<PathBuf> {
        Some(socket_dir()?.join("uri.sock"))
    }

    fn dir_is_private_and_owned(dir: &PathBuf) -> bool {
        let Ok(meta) = fs::symlink_metadata(dir) else {
            return false;
        };
        meta.file_type().is_dir() && meta.uid() == unsafe { libc::geteuid() }
    }

    /// Attempts to forward an `acmanager://` URI to an already-running `cm-rs` instance.
    pub fn try_forward(uri: &str) -> bool {
        if uri.len() as u64 > MAX_URI_BYTES || !ac_core::uri::is_uri(uri) {
            return false;
        }
        let Some(path) = socket_path() else {
            return false;
        };
        let Ok(mut stream) = UnixStream::connect(&path) else {
            return false;
        };
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        stream.write_all(uri.as_bytes()).is_ok()
            && stream.write_all(b"\n").is_ok()
            && stream.flush().is_ok()
    }

    /// Starts listening for forwarded `acmanager://` URIs.
    /// Returns `None` if another live instance already owns the socket or no private runtime dir exists.
    pub fn start_listener() -> Option<Listener> {
        let dir = socket_dir()?;
        if !dir.exists() {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(&dir).ok()?;
        }
        if !dir_is_private_and_owned(&dir) {
            return None;
        }
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));

        let path = dir.join("uri.sock");
        // Never steal a socket owned by a live instance (e.g. during concurrent headless checks).
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return None;
            }
            let _ = fs::remove_file(&path);
        }

        let listener = UnixListener::bind(&path).ok()?;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));

        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("cm-rs-uri-ipc".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let mut buf = String::new();
                    if stream.take(MAX_URI_BYTES).read_to_string(&mut buf).is_err() {
                        continue;
                    }
                    let line = buf.lines().next().unwrap_or("").trim();
                    if ac_core::uri::is_uri(line) && tx.send(line.to_owned()).is_err() {
                        break;
                    }
                }
            })
            .ok()?;

        Some(Listener { path, rx })
    }
}

#[cfg(not(unix))]
mod unix {
    use std::sync::mpsc::Receiver;

    pub struct Listener {
        pub rx: Receiver<String>,
    }

    pub fn try_forward(_uri: &str) -> bool {
        false
    }

    pub fn start_listener() -> Option<Listener> {
        None
    }
}

pub use unix::{start_listener, try_forward};
