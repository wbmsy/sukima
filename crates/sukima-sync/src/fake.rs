//! An in-memory sync server with the same rules as `server/`, for tests.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::Result;
use crate::remote::{PullPage, Remote, ServerMeta, WireRecord};

#[derive(Debug, Default)]
struct State {
    /// id -> (record, seq)
    records: BTreeMap<String, (WireRecord, u64)>,
    seq: u64,
    meta: ServerMeta,
    pushes: usize,
}

/// A fake sync server. Last writer wins on (`updated_at`, `device_id`), and
/// every accepted write gets the next sequence number.
#[derive(Debug, Default)]
pub struct FakeServer {
    state: RefCell<State>,
}

impl FakeServer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Everything stored, as the server operator would see it.
    pub fn stored(&self) -> Vec<WireRecord> {
        let state = self.state.borrow();
        let mut all: Vec<_> = state.records.values().cloned().collect();
        all.sort_by_key(|(_, seq)| *seq);
        all.into_iter().map(|(r, _)| r).collect()
    }

    pub fn meta_now(&self) -> ServerMeta {
        self.state.borrow().meta.clone()
    }

    /// Number of push requests received.
    pub fn pushes(&self) -> usize {
        self.state.borrow().pushes
    }

    /// Replaces a stored record (to simulate a misbehaving server).
    pub fn tamper(&self, id: &str, f: impl FnOnce(&mut WireRecord)) {
        if let Some((record, _)) = self.state.borrow_mut().records.get_mut(id) {
            f(record);
        }
    }
}

impl Remote for FakeServer {
    fn meta(&self) -> Result<ServerMeta> {
        Ok(self.state.borrow().meta.clone())
    }

    fn init_meta(&self, meta: &ServerMeta) -> Result<ServerMeta> {
        let mut state = self.state.borrow_mut();
        if state.meta.kdf_salt.is_none() {
            state.meta = meta.clone();
        }
        Ok(state.meta.clone())
    }

    fn push(&self, records: &[WireRecord]) -> Result<usize> {
        let mut state = self.state.borrow_mut();
        state.pushes += 1;
        let mut accepted = 0;
        for r in records {
            let newer = state.records.get(&r.id).is_none_or(|(old, _)| {
                (&r.updated_at, &r.device_id) > (&old.updated_at, &old.device_id)
            });
            if newer {
                state.seq += 1;
                let seq = state.seq;
                state.records.insert(r.id.clone(), (r.clone(), seq));
                accepted += 1;
            }
        }
        Ok(accepted)
    }

    fn pull(&self, since: u64, limit: u32) -> Result<PullPage> {
        let state = self.state.borrow();
        let mut newer: Vec<_> = state
            .records
            .values()
            .filter(|(_, seq)| *seq > since)
            .collect();
        newer.sort_by_key(|(_, seq)| *seq);
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = newer.len() > limit;
        let page: Vec<_> = newer.into_iter().take(limit).collect();
        Ok(PullPage {
            next: page.last().map_or(since, |(_, seq)| *seq),
            records: page.into_iter().map(|(r, _)| r.clone()).collect(),
            more,
        })
    }
}
