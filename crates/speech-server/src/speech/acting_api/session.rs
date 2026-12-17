use super::*;
use axum::http::{header, HeaderMap};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(600);
#[derive(Clone, Hash, Eq, PartialEq)]
struct Owner(String, Uuid, Uuid);

fn one<'a>(h: &'a HeaderMap, k: &str) -> Option<&'a str> {
    let mut all = h.get_all(k).iter();
    let v = all.next()?.to_str().ok()?;
    all.next().is_none().then_some(v)
}
fn uuid(h: &HeaderMap, key: &str) -> Result<Uuid, Error> {
    one(h, key)
        .and_then(|s| Uuid::parse_str(s).ok())
        .filter(|id| !id.is_nil())
        .ok_or(Error::Forbidden)
}
// Same-origin browser requests can omit Origin for GETs. The window and editor
// IDs only correlate; the independent server-issued nonce scopes the lease.
// A native process with local user privileges isn't an untrusted web origin.
fn owner(h: &HeaderMap, pid: &str, open: bool) -> Result<Owner, Error> {
    if h.contains_key("x-speech-agent") || !project::is_pid(pid) {
        return Err(Error::Forbidden);
    }
    let host = one(h, "host").ok_or(Error::Forbidden)?;
    let same = match one(h, header::ORIGIN.as_str()) {
        Some(origin) => {
            origin == format!("http://{host}")
                || origin == format!("https://{host}")
                || matches!(
                    origin,
                    "tauri://localhost"
                        | "http://tauri.localhost"
                        | "https://tauri.localhost"
                        | "http://localhost:5173"
                        | "http://127.0.0.1:5173"
                )
        }
        None => {
            open && !h.contains_key(header::ORIGIN)
                && one(h, "sec-fetch-site") == Some("same-origin")
        }
    };
    if !same {
        return Err(Error::Forbidden);
    }
    Ok(Owner(
        pid.into(),
        uuid(h, "x-speech-window")?,
        uuid(h, "x-acting-editor")?,
    ))
}
type Table = Mutex<HashMap<Owner, (Instant, Arc<Editor>)>>;
type Batches = Mutex<HashMap<(Owner, Uuid), Arc<batch_route::Active>>>;
type Tombstones = Mutex<HashMap<(String, String, Uuid), (Instant, Uuid)>>;
// Invalidate under the index lock, but never wait for a recorder, render
// or pending publication while preventing unrelated editors from opening.
fn expired(table: &Table, now: Instant) -> Result<Vec<Arc<Editor>>, Error> {
    let mut pending = Vec::new();
    let mut all = table.lock().map_err(|_| Error::Busy)?;
    all.retain(|_, (t, e)| {
        if now.saturating_duration_since(*t) < TTL {
            return true;
        }
        e.closed.store(true, Ordering::Release);
        pending.push(e.clone());
        false
    });
    Ok(pending)
}
fn cleanup(pending: Vec<Arc<Editor>>) {
    for e in pending {
        e.expire();
    }
}

pub(super) struct Sessions(Arc<Table>, Tombstones, Capture, bool, Arc<Batches>);
impl Sessions {
    pub fn supports_line(&self) -> bool {
        self.3
    }
    pub fn new(capture: Capture, line_enabled: bool) -> Self {
        let leases = Arc::new(Table::default());
        let weak = Arc::downgrade(&leases);
        let batches = Arc::new(Batches::default());
        let weak_batches = Arc::downgrade(&batches);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(15));
            let Some(table) = weak.upgrade() else { break };
            let now = Instant::now();
            if let Some(batches) = weak_batches.upgrade() {
                if let Ok(mut batches) = batches.lock() {
                    batches.retain(|_, batch| batch.retained(now));
                }
            }
            let Ok(pending) = expired(&table, now) else {
                break;
            };
            cleanup(pending);
        });
        Self(leases, Tombstones::default(), capture, line_enabled, batches)
    }
    pub fn close(&self, e: &Editor) -> Result<(), Error> {
        e.revoke();
        self.0
            .lock()
            .map_err(|_| Error::Busy)?
            .retain(|_, (_, v)| v.nonce != e.nonce);
        Ok(())
    }
    /// Explicit project/window close still cancels its batch even when the
    /// short-lived private lease is gone. Idle reaping never calls this.
    pub fn close_scope(&self, h: &HeaderMap, pid: &str) -> Result<(), Error> {
        match self.get(h, pid, false) {
            Ok(editor) => self.close(&editor),
            Err(error @ (Error::LeaseExpired | Error::Forbidden)) => {
                let key = (owner(h, pid, false)?, uuid(h, "x-acting-nonce")?);
                let active = self.4.lock().map_err(|_| Error::Busy)?.get(&key)
                    .filter(|batch| batch.retained(Instant::now()))
                    .cloned()
                    .ok_or(error)?;
                active.request_close()
            }
            Err(error) => Err(error),
        }
    }

    pub fn store_batch(&self, h: &HeaderMap, pid: &str, nonce: Uuid, batch: Arc<batch_route::Active>) -> Result<(), Error> {
        let key = (owner(h, pid, false)?, uuid(h, "x-acting-nonce")?);
        if key.1 != nonce {
            return Err(Error::Forbidden);
        }
        let mut batches = self.4.lock().map_err(|_| Error::Busy)?;
        let now = Instant::now();
        batches.retain(|_, batch| batch.retained(now));
        if batches.len() >= 64 && !batches.contains_key(&key) {
            return Err(Error::Busy);
        }
        batches.insert(key, batch);
        Ok(())
    }

    pub fn batch_receipt(&self, h: &HeaderMap, pid: &str, id: &str) -> Result<Arc<batch_route::Active>, Error> {
        self.batch_receipt_at(h, pid, id, Instant::now())
    }

    fn batch_receipt_at(&self, h: &HeaderMap, pid: &str, id: &str, now: Instant) -> Result<Arc<batch_route::Active>, Error> {
        let key = (owner(h, pid, false)?, uuid(h, "x-acting-nonce")?);
        // Long-batch polling must neither renew the editor nor leave its
        // samples around after ten minutes, even before the next sweep.
        self.expire_idle(now)?;
        self.4.lock().map_err(|_| Error::Busy)?.get(&key)
            .filter(|batch| batch.id == id && batch.retained(now))
            .cloned()
            .ok_or(Error::Missing)
    }

    fn expire_idle(&self, now: Instant) -> Result<(), Error> {
        let pending = expired(&self.0, now)?;
        if !pending.is_empty() {
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                drop(runtime.spawn_blocking(move || cleanup(pending)));
            } else {
                cleanup(pending);
            }
        }
        Ok(())
    }

    // A fresh lease may neither replay another window's receipt nor repeat its side effect.
    pub fn claim(&self, pid: &str, op: &str, id: Uuid, e: &Editor) -> Result<(), Error> {
        let mut keys = self.1.lock().map_err(|_| Error::Busy)?;
        let k = (pid.to_owned(), op.to_owned(), id);
        if let Some((_, nonce)) = keys.get(&k) {
            return if *nonce == e.nonce {
                Ok(())
            } else {
                Err(Error::Conflict)
            };
        }
        if keys.len() >= 8192 {
            keys.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(86400));
            if keys.len() >= 8192 {
                return Err(Error::Busy);
            }
        }
        keys.insert(k, (Instant::now(), e.nonce));
        Ok(())
    }
    pub fn get(&self, h: &HeaderMap, pid: &str, open: bool) -> Result<Arc<Editor>, Error> {
        // An existing editor read can fetch the latest project revision, but
        // cannot open another lease or extend sample authority.
        self.get_at(h, pid, open, !open || !h.contains_key("x-acting-nonce"), Instant::now())
    }

    /// Passive inbox polling must not keep recording/sample authority alive.
    pub fn peek(&self, h: &HeaderMap, pid: &str) -> Result<Arc<Editor>, Error> {
        self.get_at(h, pid, false, false, Instant::now())
    }

    fn get_at(
        &self,
        h: &HeaderMap,
        pid: &str,
        open: bool,
        touch: bool,
        now: Instant,
    ) -> Result<Arc<Editor>, Error> {
        let k = owner(h, pid, open)?;
        let nonce = if !open || h.contains_key("x-acting-nonce") {
            Some(uuid(h, "x-acting-nonce")?)
        } else {
            None
        };
        self.expire_idle(now)?;
        let mut all = self.0.lock().map_err(|_| Error::Busy)?;
        if open && nonce.is_none() && !all.contains_key(&k) {
            if all.len() >= 32 {
                return Err(Error::Busy);
            }
            all.insert(
                k.clone(),
                (now, Arc::new(Editor::new(self.2.clone(), self.3))),
            );
        }
        let (t, e) = all.get_mut(&k).ok_or(Error::LeaseExpired)?;
        if nonce.is_some_and(|nonce| nonce != e.nonce) {
            return Err(Error::Forbidden);
        }
        e.check()?;
        if touch {
            *t = (*t).max(now);
        }
        Ok(e.clone())
    }
}
type Receipt = (blake3::Hash, Option<Result<Value, Error>>);
#[derive(Default)]
pub(super) struct Replay(Mutex<HashMap<(String, Uuid), Receipt>>);
impl Replay {
    pub fn known(&self, op: &str, id: Uuid) -> Result<bool, Error> {
        Ok(self
            .0
            .lock()
            .map_err(|_| Error::Busy)?
            .contains_key(&(op.into(), id)))
    }
    pub fn begin(&self, op: &str, id: Uuid, digest: blake3::Hash) -> Result<Option<Value>, Error> {
        let mut all = self.0.lock().map_err(|_| Error::Busy)?;
        let k = (op.to_owned(), id);
        if let Some((prior, v)) = all.get(&k) {
            if prior != &digest {
                return Err(Error::Conflict);
            }
            return v.clone().ok_or(Error::Conflict)?.map(Some);
        }
        if all.len() >= 512 {
            return Err(Error::Busy);
        }
        all.insert(k, (digest, None));
        Ok(None)
    }
    pub fn finish(&self, op: String, id: Uuid, v: Result<Value, Error>) -> Result<Value, Error> {
        let mut all = self.0.lock().map_err(|_| Error::Busy)?;
        let recheck = op == "line/recheck";
        let (_, r) = all.get_mut(&(op, id)).ok_or(Error::Conflict)?;
        *r = Some(match &v {
            Ok(view) if recheck => Ok(json!({"review":view["id"]})),
            _ => v.clone(),
        });
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("host", "127.0.0.1:8797".parse().unwrap());
        h.insert("origin", "http://127.0.0.1:8797".parse().unwrap());
        for k in ["x-speech-window", "x-acting-editor"] {
            h.insert(k, Uuid::new_v4().to_string().parse().unwrap());
        }
        h
    }
    #[test]
    fn nonce_is_project_and_editor_bound_and_not_an_agent_credential() {
        let mut h = headers();
        let s = Sessions::new(Capture::new(), false);
        let pid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let e = s.get(&h, pid, true).unwrap();
        assert!(s.get(&h, pid, false).is_err());
        h.insert("x-acting-nonce", e.nonce.to_string().parse().unwrap());
        assert!(s.get(&h, pid, false).is_ok());
        assert!(s
            .get(&h, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", false)
            .is_err());
        for (k, v) in [
            ("x-speech-agent", "1"),
            ("origin", "https://foreign.invalid"),
            ("x-acting-editor", "00000000-0000-4000-b000-000000000000"),
        ] {
            let mut forged = h.clone();
            forged.insert(k, v.parse().unwrap());
            assert!(s.get(&forged, pid, false).is_err());
        }
    }
    #[test]
    fn expiry_revokes_immediately_without_holding_other_editors_hostage() {
        let h = headers();
        let s = Sessions::new(Capture::new(), false);
        let old = s.get(&h, "project", true).unwrap();
        let admission = old.live().unwrap();
        let pending = expired(&s.0, Instant::now() + TTL).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(matches!(old.check(), Err(Error::Conflict)));
        let next = s.get(&h, "project", true).unwrap();
        assert_ne!(next.scope_key, old.scope_key);
        assert_ne!(next.nonce, old.nonce);
        drop(admission);
        cleanup(pending);
        next.check().unwrap();
    }
    #[test]
    fn authenticated_inbox_poll_never_refreshes_or_opens_an_editor_lease() {
        let mut h = headers();
        let s = Sessions::new(Capture::new(), false);
        let now = Instant::now();
        let pid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        assert!(s.peek(&h, pid).is_err());
        let first = s.get_at(&h, pid, true, true, now).unwrap();
        h.insert("x-acting-nonce", first.nonce.to_string().parse().unwrap());
        let key = owner(&h, pid, false).unwrap();
        assert!(Arc::ptr_eq(&first, &s.peek(&h, pid).unwrap()));
        assert_eq!(s.0.lock().unwrap().get(&key).unwrap().0, now);
        let near = now + TTL - Duration::from_secs(1);
        assert!(s.get_at(&h, pid, false, false, near).is_ok());
        assert!(Arc::ptr_eq(&first, &s.get_at(&h, pid, true, false, near).unwrap()));
        assert_eq!(s.0.lock().unwrap().get(&key).unwrap().0, now);
        assert!(matches!(
            s.get_at(&h, pid, false, false, now + TTL),
            Err(Error::LeaseExpired)
        ));
        assert!(matches!(first.check(), Err(Error::Conflict)));
        assert!(s.peek(&h, pid).is_err());

        assert!(matches!(s.get_at(&h, pid, true, false, now + TTL), Err(Error::LeaseExpired)));
        h.remove("x-acting-nonce");
        let reopened = s.get_at(&h, pid, true, true, now + TTL).unwrap();
        h.insert(
            "x-acting-nonce",
            reopened.nonce.to_string().parse().unwrap(),
        );
        let deliberate = now + TTL + Duration::from_secs(1);
        s.get_at(&h, pid, false, true, deliberate).unwrap();
        assert_eq!(s.0.lock().unwrap().get(&key).unwrap().0, deliberate);
    }
    #[test]
    fn idle_private_lease_expires_while_its_exact_batch_remains_available() {
        let mut h = headers();
        let capture = Capture::new();
        let sessions = Sessions::new(capture.clone(), false);
        let now = Instant::now();
        let pid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let e = sessions.get_at(&h, pid, true, true, now).unwrap();
        h.insert("x-acting-nonce", e.nonce.to_string().parse().unwrap());
        let scope = Scope { pid: pid.into(), owner: e.nonce, expected_revision: 4 };
        let wav = crate::audio::wavio::encode_wav(&[0.1; 16_000], 16_000, 1);
        let intent = serde_json::from_value(json!({"purpose":"style","sampleLang":"en","storage":"session","consent":true})).unwrap();
        let preview = capture.import(scope.clone(), intent, &wav).unwrap();
        assert!(capture.listen(&scope, &preview.asset_id).is_ok());

        let (active, outcome) = batch_route::seed_test_run(&e, "only-batch", 4);
        sessions.store_batch(&h, pid, e.nonce, active).unwrap();
        let later = now + TTL + Duration::from_secs(5);
        let receipt = sessions.batch_receipt_at(&h, pid, "only-batch", later).unwrap();
        assert_eq!(receipt.status(4, false).unwrap(), json!({"running":true,"outcome":null,"cancel_requested":false}));
        assert!(matches!(sessions.peek(&h, pid), Err(Error::LeaseExpired)));
        assert!(capture.listen(&scope, &preview.asset_id).is_err());
        assert!(e.check().is_err());
        assert!(matches!(receipt.status(5, true), Err(Error::Conflict)));
        assert_eq!(receipt.status(4, false).unwrap()["cancel_requested"], false);
        let mut foreign = h.clone();
        foreign.insert("x-acting-editor", Uuid::new_v4().to_string().parse().unwrap());
        assert!(matches!(sessions.batch_receipt_at(&foreign, pid, "only-batch", later), Err(Error::Missing)));
        assert!(matches!(sessions.batch_receipt_at(&h, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "only-batch", later), Err(Error::Missing)));
        foreign.insert("x-speech-agent", "1".parse().unwrap());
        assert!(matches!(sessions.batch_receipt_at(&foreign, pid, "only-batch", later), Err(Error::Forbidden)));

        // New editor nonce cannot list or cancel an old batch; exact original scope can.
        let mut fresh = h.clone();
        fresh.remove("x-acting-nonce");
        let new = sessions.get_at(&fresh, pid, true, true, later).unwrap();
        fresh.insert("x-acting-nonce", new.nonce.to_string().parse().unwrap());
        assert!(matches!(sessions.batch_receipt_at(&fresh, pid, "only-batch", later), Err(Error::Missing)));
        sessions.close_scope(&h, pid).unwrap();
        assert_eq!(receipt.status(4, false).unwrap()["cancel_requested"], true);
        *outcome.lock().unwrap() = Some(batch::Outcome {
            stop: batch::Stop::Cancelled, revision: 5, published: vec![batch::Receipt {
                block_id: "b1".into(), plan_id: "reviewed".into(), take: 1, revision: 5,
            }], already_current: vec![], next_block: Some("b2".into()),
        });
        let result = sessions.batch_receipt_at(&h, pid, "only-batch", later).unwrap().status(4, false).unwrap();
        assert_eq!(result["outcome"]["published"][0]["blockId"], "b1");
        assert_eq!(result["outcome"]["nextBlock"], "b2");
        assert!(matches!(sessions.batch_receipt_at(&h, pid, "only-batch", now + batch::MAX_RUNTIME + Duration::from_secs(31 * 60)), Err(Error::Missing)));
    }

    #[test]
    fn reopening_cannot_spend_another_lease_receipt() {
        let h = headers();
        let s = Sessions::new(Capture::new(), false);
        let a = s.get(&h, "project", true).unwrap();
        let id = Uuid::new_v4();
        s.claim("project", "candidate", id, &a).unwrap();
        s.close(&a).unwrap();
        let b = s.get(&h, "project", true).unwrap();
        assert_ne!(a.nonce, b.nonce);
        assert!(s.claim("project", "candidate", id, &b).is_err());
        assert!(s.claim("project", "apply", id, &b).is_ok());
    }
    #[test]
    fn line_recheck_replays_only_an_opaque_current_view_key() {
        let r = Replay::default();
        let id = Uuid::new_v4();
        let digest = blake3::hash(b"private");
        let op = "line/recheck";
        assert!(r.begin(op, id, digest).unwrap().is_none());
        let view = json!({"id":"receipt","transcript":"private","timings":[{"id":"private"}]});
        assert_eq!(r.finish(op.into(), id, Ok(view.clone())).unwrap(), view);
        assert_eq!(
            r.begin(op, id, digest).unwrap(),
            Some(json!({"review":"receipt"}))
        );
        assert!(r.begin(op, id, blake3::hash(b"changed")).is_err());
    }

    #[test]
    fn replay_does_not_execute_twice_or_let_other_payloads_claim_the_result() {
        let r = Replay::default();
        let id = Uuid::new_v4();
        let digest = blake3::hash(b"one");
        assert_eq!(r.begin("apply", id, digest).unwrap(), None);
        assert!(r.begin("apply", id, digest).is_err());
        r.finish("apply".into(), id, Ok(json!(12))).unwrap();
        assert_eq!(r.begin("apply", id, digest).unwrap(), Some(json!(12)));
        assert!(r.begin("apply", id, blake3::hash(b"two")).is_err());
        assert_eq!(r.begin("undo", id, digest).unwrap(), None);
    }
}
