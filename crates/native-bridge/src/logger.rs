use std::fs::OpenOptions;
use std::io::Write;
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;

static LOG_TX: OnceLock<Sender<String>> = OnceLock::new();
static LOG_PATH: OnceLock<String> = OnceLock::new();

/// Initialize the dedicated background MPSC logger writing to `native_bridge.log`
/// so Unity's main/physics threads never block on disk I/O.
pub fn init_async_logger(log_path: &str) {
    let _ = LOG_PATH.set(log_path.to_string());
    let path = log_path.to_string();
    let _ = LOG_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        let _ = std::thread::Builder::new()
            .name("teyvat-native-log".to_string())
            .spawn(move || {
                if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
                    while let Ok(line) = rx.recv() {
                        let _ = writeln!(file, "{line}");
                        let _ = file.flush();
                    }
                }
            });
        tx
    });
}

/// Enqueue a log line without blocking the caller thread.
pub fn log_async(msg: impl Into<String>) {
    if let Some(tx) = LOG_TX.get() {
        let _ = tx.send(msg.into());
    }
}

/// Write and flush a rare diagnostic milestone synchronously so it survives immediate crashes.
pub fn log_sync(msg: impl AsRef<str>) {
    if let Some(path) = LOG_PATH.get() {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{}", msg.as_ref());
            let _ = file.flush();
        }
    }
}
