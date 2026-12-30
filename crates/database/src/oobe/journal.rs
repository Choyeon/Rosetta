//! Bounded, ephemeral progress log. No credentials, free-form logs, or URLs.
use futures_util::{Stream, StreamExt, stream};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::broadcast;

const CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Step(u8),
    Done,
    Error,
}

pub enum Frame {
    Connected(usize),
    Update(Progress),
    Ping,
    Timeout,
}

struct Log {
    history: VecDeque<Progress>,
    sender: broadcast::Sender<Progress>,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            history: VecDeque::new(),
            sender: broadcast::channel(CAPACITY).0,
        }
    }
}

#[derive(Default, Clone)]
pub struct Journal(Arc<Mutex<Log>>);

impl Journal {
    fn lock(&self) -> MutexGuard<'_, Log> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn publish(&self, event: Progress) -> bool {
        let mut log = self.lock();
        if matches!(log.history.back(), Some(Progress::Done | Progress::Error))
            || matches!(event, Progress::Step(101..))
        {
            return false;
        }
        if log.history.len() == CAPACITY {
            log.history.pop_front();
        }
        log.history.push_back(event);
        let _ = log.sender.send(event);
        true
    }

    /// End all old subscriptions before accepting a new batch.
    pub fn clear(&self) {
        *self.lock() = Log::default();
    }

    /// Snapshot and subscribe under the same lock so no update can slip between.
    pub fn subscribe<T, F>(&self, encode: F) -> impl Stream<Item = T> + Send + 'static + use<T, F>
    where
        T: Send + 'static,
        F: Fn(Frame) -> T + Send + 'static,
    {
        let log = self.lock();
        let cursor = Cursor {
            history: log.history.clone(),
            live: log.sender.subscribe(),
            idle: 0,
            connected: false,
            finished: false,
        };
        stream::unfold(cursor, |mut cursor| async move {
            if cursor.finished {
                return None;
            }
            let frame = cursor.next().await;
            cursor.finished = matches!(
                frame,
                Frame::Timeout | Frame::Update(Progress::Done | Progress::Error)
            );
            Some((frame, cursor))
        })
        .map(encode)
    }
}

struct Cursor {
    history: VecDeque<Progress>,
    live: broadcast::Receiver<Progress>,
    idle: u8,
    connected: bool,
    finished: bool,
}

impl Cursor {
    async fn next(&mut self) -> Frame {
        if !self.connected {
            self.connected = true;
            return Frame::Connected(self.history.len());
        }
        if let Some(event) = self.history.pop_front() {
            return Frame::Update(event);
        }
        match tokio::time::timeout(Duration::from_secs(15), self.live.recv()).await {
            Ok(Ok(event)) => {
                self.idle = 0;
                Frame::Update(event)
            }
            Ok(Err(_)) => Frame::Update(Progress::Error),
            Err(_) => {
                self.idle += 1;
                if self.idle >= 40 {
                    Frame::Timeout
                } else {
                    Frame::Ping
                }
            }
        }
    }
}
