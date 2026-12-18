use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

use chrono::{TimeZone, Utc};
use sukima_core::{DeviceId, Energy, Hlc, Meta, Place, Priority, Repeat, Task, Uuid};

use super::*;
use crate::crypto::FAST;
use crate::fake::FakeServer;

/// A minimal local database: records by id, a dirty set and a cursor.
#[derive(Default)]
struct Mem {
    records: BTreeMap<Uuid, SyncRecord>,
    dirty: BTreeSet<Uuid>,
    cursor: u64,
}

impl Mem {
    fn add_task(&mut self, n: u128, title: &str, hlc: u64, device: &str) {
        let task = Task {
            meta: Meta::new(Uuid::from_u128(n), Hlc::new(hlc, 0), DeviceId::new(device)),
            title: title.to_owned(),
            estimate_min: 5,
            place: Place::default(),
            energy: Energy::default(),
            priority: Priority::default(),
            notes: String::new(),
            done_at: None,
            repeat: Repeat::default(),
            scheduled: None,
        };
        self.records.insert(task.meta.id, SyncRecord::Task(task));
        self.dirty.insert(Uuid::from_u128(n));
    }

    fn title(&self, n: u128) -> Option<&str> {
        match self.records.get(&Uuid::from_u128(n))? {
            SyncRecord::Task(t) => Some(&t.title),
            _ => None,
        }
    }
}

impl SyncLocal for Mem {
    type Error = Infallible;

    fn sync_outbox(&self, limit: usize) -> std::result::Result<Vec<SyncRecord>, Infallible> {
        Ok(self
            .dirty
            .iter()
            .take(limit)
            .map(|id| self.records[id].clone())
            .collect())
    }

    fn mark_sent(&mut self, sent: &[SyncRecord]) -> std::result::Result<(), Infallible> {
        for r in sent {
            self.dirty.remove(&r.meta().id);
        }
        Ok(())
    }

    fn apply_received(
        &mut self,
        records: &[SyncRecord],
        cursor: u64,
        _now: DateTime<Utc>,
    ) -> std::result::Result<usize, Infallible> {
        let mut applied = 0;
        for r in records {
            let wins = self
                .records
                .get(&r.meta().id)
                .is_none_or(|old| r.meta().supersedes(old.meta()));
            if wins {
                self.records.insert(r.meta().id, r.clone());
                applied += 1;
            }
        }
        self.cursor = cursor;
        Ok(applied)
    }

    fn sync_cursor(&self) -> std::result::Result<u64, Infallible> {
        Ok(self.cursor)
    }
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap()
}

#[test]
fn first_device_sets_up_the_server_and_others_must_match() {
    let server = FakeServer::new();
    let key_a = connect(&server, "my passphrase", FAST).unwrap();
    let meta = server.meta_now();
    assert_eq!(meta.kdf.as_deref(), Some("argon2id;v=19;m=64;t=1;p=1"));
    assert!(meta.kdf_salt.is_some() && meta.key_check.is_some());

    // A second device: the stored parameters win over its own defaults.
    let key_b = connect(&server, "my passphrase", KdfParams::DEFAULT).unwrap();
    assert_eq!(*key_a.to_base64(), *key_b.to_base64());
    assert_eq!(server.meta_now(), meta, "meta is set only once");

    assert!(matches!(
        connect(&server, "wrong passphrase", FAST),
        Err(SyncError::WrongPassphrase)
    ));
}

#[test]
fn records_travel_encrypted_between_devices() {
    let server = FakeServer::new();
    let key = connect(&server, "pw", FAST).unwrap();
    let (mut a, mut b) = (Mem::default(), Mem::default());
    a.add_task(1, "スケール練習", 100, "a");
    a.add_task(2, "メールを返す", 101, "a");

    let s = sync(&server, &key, &mut a, now()).unwrap();
    assert_eq!(s.sent, 2);
    assert!(a.dirty.is_empty());
    for stored in server.stored() {
        assert!(!stored.ciphertext.contains("スケール"));
        let raw = crate::crypto::unb64(&stored.ciphertext, "ct").unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("練習"));
        assert_eq!(stored.kind, "task");
    }

    let s = sync(&server, &key, &mut b, now()).unwrap();
    assert_eq!((s.sent, s.received, s.applied), (0, 2, 2));
    assert_eq!(b.title(1), Some("スケール練習"));
    assert_eq!(b.cursor, 2);

    // Nothing new: an empty pull.
    let s = sync(&server, &key, &mut b, now()).unwrap();
    assert_eq!((s.sent, s.received), (0, 0));
}

#[test]
fn last_writer_wins_across_devices() {
    let server = FakeServer::new();
    let key = connect(&server, "pw", FAST).unwrap();
    let (mut a, mut b) = (Mem::default(), Mem::default());
    a.add_task(1, "old", 100, "a");
    sync(&server, &key, &mut a, now()).unwrap();
    sync(&server, &key, &mut b, now()).unwrap();

    // Both edit; b's edit is later.
    a.add_task(1, "edited on a", 200, "a");
    b.add_task(1, "edited on b", 300, "b");
    sync(&server, &key, &mut a, now()).unwrap();
    sync(&server, &key, &mut b, now()).unwrap();
    sync(&server, &key, &mut a, now()).unwrap();
    assert_eq!(a.title(1), Some("edited on b"));
    assert_eq!(b.title(1), Some("edited on b"));
}

#[test]
fn large_batches_are_split() {
    let server = FakeServer::new();
    let key = connect(&server, "pw", FAST).unwrap();
    let mut a = Mem::default();
    let n = MAX_PUSH * 2 + 5;
    for i in 0..n {
        a.add_task(i as u128 + 1, "t", 100 + i as u64, "a");
    }
    let s = sync(&server, &key, &mut a, now()).unwrap();
    assert_eq!(s.sent, n);
    assert_eq!(server.pushes(), 3);
    let mut b = Mem::default();
    let s = sync(&server, &key, &mut b, now()).unwrap();
    assert_eq!(s.applied, n);
    assert_eq!(b.records.len(), n);
}

#[test]
fn tampering_is_detected_and_nothing_is_applied() {
    let server = FakeServer::new();
    let key = connect(&server, "pw", FAST).unwrap();
    let mut a = Mem::default();
    a.add_task(1, "one", 100, "a");
    a.add_task(2, "two", 101, "a");
    sync(&server, &key, &mut a, now()).unwrap();
    let stored = server.stored();
    let id1 = stored[0].id.clone();

    // Swap in record 2's ciphertext: the AAD (id) no longer matches.
    let (nonce2, ct2) = (stored[1].nonce.clone(), stored[1].ciphertext.clone());
    server.tamper(&id1, |r| {
        r.nonce = nonce2;
        r.ciphertext = ct2;
    });
    let mut b = Mem::default();
    assert!(matches!(
        sync(&server, &key, &mut b, now()),
        Err(SyncError::Decrypt(_))
    ));
    assert_eq!(b.cursor, 0);
    assert!(b.records.is_empty());

    // A newer timestamp on an old ciphertext is caught too.
    let server = FakeServer::new();
    let key = connect(&server, "pw", FAST).unwrap();
    let mut a = Mem::default();
    a.add_task(1, "one", 100, "a");
    sync(&server, &key, &mut a, now()).unwrap();
    let id = server.stored()[0].id.clone();
    server.tamper(&id, |r| r.updated_at = Hlc::new(999, 0).to_string());
    assert!(matches!(
        sync(&server, &key, &mut Mem::default(), now()),
        Err(SyncError::Decrypt(_))
    ));
}

#[test]
fn a_different_key_cannot_read_records() {
    let server = FakeServer::new();
    let key = connect(&server, "pw", FAST).unwrap();
    let mut a = Mem::default();
    a.add_task(1, "one", 100, "a");
    sync(&server, &key, &mut a, now()).unwrap();
    let other = crate::crypto::derive_key("pw", b"another salt 123", FAST).unwrap();
    assert!(matches!(
        sync(&server, &other, &mut Mem::default(), now()),
        Err(SyncError::Decrypt(_))
    ));
}
