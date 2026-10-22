//! Spawning background tasks from any thread.
//!
//! Synchronous Tauri commands run on the main (UI) thread, which is not inside a
//! Tokio runtime, so a bare `tokio::spawn` there panics ("no reactor running") —
//! and with `panic = "abort"` in release that kills the whole app. This helper
//! uses the current runtime when there is one (async commands, jobs, tests) and
//! Tauri's global runtime otherwise.

use std::future::Future;

pub fn spawn<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn(future);
        }
        Err(_) => {
            tauri::async_runtime::spawn(future);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn spawns_from_a_thread_without_a_runtime() {
        // Simulates a synchronous Tauri command on the main thread.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current().is_err());
            spawn(async move {
                tx.send(42).unwrap();
            });
        })
        .join()
        .expect("spawning outside a runtime must not panic");
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 42);
    }
}
