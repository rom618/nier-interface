use crate::engine::{EngineError, EngineEvent, EngineResult, WorkerHandle};
use crate::util::sync::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Default)]
pub struct Feed {
    rx: Mutex<Option<mpsc::Receiver<EngineEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Feed {
    pub fn set_rx(&self, rx: mpsc::Receiver<EngineEvent>) {
        *lock(&self.rx) = Some(rx);
    }

    pub fn set_task(&self, task: tokio::task::JoinHandle<()>) {
        *lock(&self.task) = Some(task);
    }

    pub fn take_events(&self) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        lock(&self.rx).take().ok_or_else(|| EngineError::Failed("events already taken".into()))
    }

    pub fn take_task(&self) -> Option<tokio::task::JoinHandle<()>> {
        lock(&self.task).take()
    }

    pub fn abort(&self) {
        if let Some(task) = self.take_task() {
            task.abort();
        }
    }
}

pub struct Workers<R> {
    map: Mutex<HashMap<String, Arc<R>>>,
}

impl<R> Default for Workers<R> {
    fn default() -> Self {
        Self { map: Mutex::new(HashMap::new()) }
    }
}

impl<R> Workers<R> {
    pub fn get(&self, handle: &WorkerHandle) -> EngineResult<Arc<R>> {
        lock(&self.map).get(&handle.name).cloned().ok_or_else(|| EngineError::NoWorker(handle.name.clone()))
    }

    pub fn insert(&self, name: &str, rt: Arc<R>) {
        lock(&self.map).insert(name.to_string(), rt);
    }

    pub fn remove(&self, name: &str) -> Option<Arc<R>> {
        lock(&self.map).remove(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_get_insert_remove() {
        let w: Workers<u8> = Workers::default();
        let h = WorkerHandle { name: "a".into() };
        assert!(matches!(w.get(&h), Err(EngineError::NoWorker(n)) if n == "a"));
        w.insert("a", Arc::new(1));
        assert_eq!(*w.get(&h).unwrap(), 1);
        assert_eq!(*w.remove("a").unwrap(), 1);
        assert!(w.remove("a").is_none());
    }

    #[test]
    fn events_are_taken_once() {
        let f = Feed::default();
        let (_tx, rx) = mpsc::channel(1);
        f.set_rx(rx);
        assert!(f.take_events().is_ok());
        assert!(matches!(f.take_events(), Err(EngineError::Failed(m)) if m == "events already taken"));
    }
}
