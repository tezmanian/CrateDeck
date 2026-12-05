//! Background writer: the library hands its changes to a thread that owns
//! the database connection, so the GUI thread never waits for the disk.
//!
//! Changes are written in order. A single change is written at once in its
//! own short transaction; when many are queued (scan, analysis of many
//! tracks, import) they are written together in one transaction. Dropping
//! the writer writes everything still queued.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::store::{Store, WriteOp};
use crate::Result;

/// Most changes written in one transaction.
const MAX_BATCH: usize = 20_000;

enum Msg {
    Op(WriteOp),
    /// Answer once everything before it is written.
    Flush(Sender<()>),
    /// Write a consistent copy (after everything before it).
    Backup(PathBuf, Sender<Result<()>>),
    Stop,
}

/// Handle of the writer thread.
pub(crate) struct Writer {
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
    /// Last write error (shown by the app).
    pub(crate) error: Arc<Mutex<Option<String>>>,
}

impl Writer {
    pub(crate) fn start(store: Box<dyn Store>) -> Self {
        let (tx, rx) = channel();
        let error = Arc::new(Mutex::new(None));
        let err = error.clone();
        let handle = std::thread::Builder::new()
            .name("library-writer".into())
            .spawn(move || run(store, rx, err))
            .ok();
        Self { tx, handle, error }
    }

    pub(crate) fn send(&self, op: WriteOp) {
        let _ = self.tx.send(Msg::Op(op));
    }

    /// Wait until everything queued so far is on disk.
    pub(crate) fn flush(&self) {
        let (tx, rx) = channel();
        if self.tx.send(Msg::Flush(tx)).is_ok() {
            let _ = rx.recv();
        }
    }

    /// Consistent copy of the database (after everything queued).
    pub(crate) fn backup(&self, to: PathBuf) -> Result<()> {
        self.backup_async(to)
            .recv()
            .map_err(|e| crate::LibraryError::Db(e.to_string()))?
    }

    /// Start a copy; the answer arrives on the returned channel.
    pub(crate) fn backup_async(&self, to: PathBuf) -> Receiver<Result<()>> {
        let (tx, rx) = channel();
        let _ = self.tx.send(Msg::Backup(to, tx));
        rx
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(mut store: Box<dyn Store>, rx: Receiver<Msg>, error: Arc<Mutex<Option<String>>>) {
    let mut pending: Option<Msg> = None;
    loop {
        let msg = match pending.take() {
            Some(m) => m,
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => return,
            },
        };
        match msg {
            Msg::Op(op) => {
                let mut batch = vec![op];
                while batch.len() < MAX_BATCH {
                    match rx.try_recv() {
                        Ok(Msg::Op(o)) => batch.push(o),
                        Ok(other) => {
                            pending = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                if let Err(e) = store.apply(&batch) {
                    tracing::error!("Bibliothek: Schreiben fehlgeschlagen: {e}");
                    if let Ok(mut g) = error.lock() {
                        *g = Some(e.to_string());
                    }
                }
            }
            Msg::Flush(reply) => {
                let _ = reply.send(());
            }
            Msg::Backup(to, reply) => {
                let _ = reply.send(store.backup_to(&to));
            }
            Msg::Stop => return,
        }
    }
}
