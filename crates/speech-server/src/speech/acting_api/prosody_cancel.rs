//! Bounded per-editor cancellation for direct Prosody requests. No report cache.
use super::Error;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

const MAX_EARLY: usize = 16;
type Key = (u64, Uuid);

#[derive(Default)]
struct State {
    active: Option<(Key, Arc<AtomicBool>)>,
    // The cancel may reach the server before the check is admitted. The
    // bounded record applies only to the exact request/revision in this editor.
    recent: VecDeque<Key>,
}

#[derive(Default)]
pub(super) struct ProsodyRequests(Arc<Mutex<State>>);
pub(super) struct Active {
    state: Arc<Mutex<State>>,
    key: Key,
    cancelled: Arc<AtomicBool>,
}

impl ProsodyRequests {
    pub fn begin(&self, revision: u64, id: Uuid) -> Result<Active, Error> {
        let key = (revision, id);
        let mut state = self.0.lock().map_err(|_| Error::Busy)?;
        if state.recent.contains(&key) {
            return Err(Error::Conflict);
        }
        if state.active.is_some() {
            return Err(Error::Busy);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        state.active = Some((key, cancelled.clone()));
        Ok(Active {
            state: self.0.clone(),
            key,
            cancelled,
        })
    }

    pub fn cancel(&self, revision: u64, id: Uuid) -> Result<(), Error> {
        let key = (revision, id);
        let mut state = self.0.lock().map_err(|_| Error::Busy)?;
        if let Some((active, flag)) = &state.active {
            if *active == key {
                flag.store(true, Ordering::Release);
            }
        }
        if !state.recent.contains(&key) {
            if state.recent.len() == MAX_EARLY {
                state.recent.pop_front();
            }
            state.recent.push_back(key);
        }
        Ok(())
    }
}

impl Active {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(|fault| fault.into_inner());
        if state
            .active
            .as_ref()
            .is_some_and(|(key, _)| *key == self.key)
        {
            state.active = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_is_exact_and_new_work_waits_for_the_cancelled_worker() {
        let slot = ProsodyRequests::default();
        let first = Uuid::new_v4();
        let next = Uuid::new_v4();
        let active = slot.begin(12, first).unwrap();
        slot.cancel(11, first).unwrap();
        slot.cancel(12, Uuid::new_v4()).unwrap();
        assert!(!active.is_cancelled());
        slot.cancel(12, first).unwrap();
        assert!(active.is_cancelled());
        assert!(matches!(slot.begin(12, next), Err(Error::Busy)));
        drop(active);
        assert!(matches!(slot.begin(12, first), Err(Error::Conflict)));
        assert!(!slot.begin(12, next).unwrap().is_cancelled());
    }

    #[test]
    fn reordered_cancel_refuses_only_the_matching_revision_and_is_bounded() {
        let slot = ProsodyRequests::default();
        let id = Uuid::new_v4();
        slot.cancel(5, id).unwrap();
        assert!(matches!(slot.begin(5, id), Err(Error::Conflict)));
        assert!(!slot.begin(6, id).unwrap().is_cancelled());
        for _ in 0..(2 * MAX_EARLY) {
            slot.cancel(5, Uuid::new_v4()).unwrap();
        }
        assert_eq!(slot.0.lock().unwrap().recent.len(), MAX_EARLY);
    }
}
