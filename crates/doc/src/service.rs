//! Async worker thread and channel-based [`DocService`] for the GUI.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::{
    DocId, DocInfo, DocumentEngine, PageFormat, PageRender, PageText, SearchHit, SeekResult,
};

/// Commands sent from the GUI thread to the background document worker.
#[derive(Debug)]
pub enum DocCommand {
    Load {
        request_id: u64,
        path: PathBuf,
    },
    Close {
        request_id: u64,
        doc_id: DocId,
    },
    Seek {
        request_id: u64,
        doc_id: DocId,
        page: u32,
    },
    ViewPage {
        request_id: u64,
        doc_id: DocId,
        page: u32,
        dpi: u32,
        format: PageFormat,
    },
    GetText {
        request_id: u64,
        doc_id: DocId,
        start_page: u32,
        end_page: u32,
    },
    Search {
        request_id: u64,
        doc_id: DocId,
        query: String,
        case_sensitive: bool,
    },
}

/// Responses emitted by [`DocService`].
#[derive(Debug)]
pub enum DocResponse {
    Loaded(DocInfo),
    Closed(DocId),
    Seeked(SeekResult),
    Page(PageRender),
    Text(Vec<PageText>),
    Search(Vec<SearchHit>),
}

/// Event sent back to the GUI thread.
#[derive(Debug)]
pub struct DocEvent {
    pub request_id: u64,
    pub result: Result<DocResponse, String>,
}

/// Callback invoked from the document worker thread whenever a [`DocEvent`] is queued.
pub type DocEventWaker = Arc<dyn Fn() + Send + Sync>;

/// Handle used by the GUI to submit document work without blocking rendering.
#[derive(Clone)]
pub struct DocService {
    tx: Sender<DocCommand>,
    waker: Arc<Mutex<Option<DocEventWaker>>>,
}

impl fmt::Debug for DocService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocService").finish_non_exhaustive()
    }
}

impl DocService {
    /// Start the document worker and return a client handle plus its event
    /// receiver. The worker exits when the handle is dropped.
    #[must_use]
    pub fn spawn() -> (Self, Receiver<DocEvent>) {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let waker: Arc<Mutex<Option<DocEventWaker>>> = Arc::new(Mutex::new(None));
        let worker_waker = Arc::clone(&waker);
        thread::Builder::new()
            .name("sqwakvox-doc".into())
            .spawn(move || run_worker(command_rx, event_tx, worker_waker))
            .expect("spawn document worker");
        (
            Self {
                tx: command_tx,
                waker,
            },
            event_rx,
        )
    }

    /// Install a callback (e.g. `egui::Context::request_repaint`) invoked whenever
    /// the document worker finishes an operation and emits a [`DocEvent`].
    pub fn set_waker(&self, waker: DocEventWaker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    fn send(&self, command: DocCommand) {
        let _ = self.tx.send(command);
    }

    pub fn load(&self, request_id: u64, path: impl Into<PathBuf>) {
        self.send(DocCommand::Load {
            request_id,
            path: path.into(),
        });
    }

    pub fn close(&self, request_id: u64, doc_id: DocId) {
        self.send(DocCommand::Close { request_id, doc_id });
    }

    pub fn seek(&self, request_id: u64, doc_id: DocId, page: u32) {
        self.send(DocCommand::Seek {
            request_id,
            doc_id,
            page,
        });
    }

    pub fn view_page(
        &self,
        request_id: u64,
        doc_id: DocId,
        page: u32,
        dpi: u32,
        format: PageFormat,
    ) {
        self.send(DocCommand::ViewPage {
            request_id,
            doc_id,
            page,
            dpi,
            format,
        });
    }

    pub fn get_text(&self, request_id: u64, doc_id: DocId, start_page: u32, end_page: u32) {
        self.send(DocCommand::GetText {
            request_id,
            doc_id,
            start_page,
            end_page,
        });
    }

    pub fn search(
        &self,
        request_id: u64,
        doc_id: DocId,
        query: impl Into<String>,
        case_sensitive: bool,
    ) {
        self.send(DocCommand::Search {
            request_id,
            doc_id,
            query: query.into(),
            case_sensitive,
        });
    }
}

/// Allocate a fresh request id for GUI -> document-worker calls.
#[must_use]
pub fn next_request_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn run_worker(
    commands: Receiver<DocCommand>,
    events: Sender<DocEvent>,
    waker: Arc<Mutex<Option<DocEventWaker>>>,
) {
    let mut engine = DocumentEngine::new();
    while let Ok(command) = commands.recv() {
        let event = match command {
            DocCommand::Load { request_id, path } => DocEvent {
                request_id,
                result: engine
                    .load(path)
                    .map(DocResponse::Loaded)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::Close { request_id, doc_id } => DocEvent {
                request_id,
                result: engine
                    .close(&doc_id)
                    .map(|()| DocResponse::Closed(doc_id))
                    .map_err(|e| e.to_string()),
            },
            DocCommand::Seek {
                request_id,
                doc_id,
                page,
            } => DocEvent {
                request_id,
                result: engine
                    .seek(&doc_id, page)
                    .map(DocResponse::Seeked)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::ViewPage {
                request_id,
                doc_id,
                page,
                dpi,
                format,
            } => DocEvent {
                request_id,
                result: engine
                    .view_page(&doc_id, page, dpi, format)
                    .map(DocResponse::Page)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::GetText {
                request_id,
                doc_id,
                start_page,
                end_page,
            } => DocEvent {
                request_id,
                result: engine
                    .get_text(&doc_id, start_page, end_page)
                    .map(DocResponse::Text)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::Search {
                request_id,
                doc_id,
                query,
                case_sensitive,
            } => DocEvent {
                request_id,
                result: engine
                    .search(&doc_id, &query, case_sensitive)
                    .map(DocResponse::Search)
                    .map_err(|e| e.to_string()),
            },
        };
        if events.send(event).is_err() {
            break;
        }
        if let Some(wake) = waker.lock().unwrap().clone() {
            wake();
        }
    }
}
