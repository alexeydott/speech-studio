use super::*;
use axum::http::{header, HeaderMap};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(1800);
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
pub(super) struct Sessions(Mutex<HashMap<Owner, (Instant, Arc<Editor>)>>);
impl Sessions {
    pub fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
    pub fn get(&self, h: &HeaderMap, pid: &str, open: bool) -> Result<Arc<Editor>, Error> {
        let k = owner(h, pid, open)?;
        let mut all = self.0.lock().map_err(|_| Error::Busy)?;
        all.retain(|_, (t, _)| t.elapsed() < TTL);
        if open && !all.contains_key(&k) {
            if all.len() >= 32 {
                return Err(Error::Busy);
            }
            all.insert(k.clone(), (Instant::now(), Arc::new(Editor::new())));
        }
        let (t, e) = all.get_mut(&k).ok_or(Error::Conflict)?;
        if !open && uuid(h, "x-acting-nonce")? != e.nonce {
            return Err(Error::Forbidden);
        }
        *t = Instant::now();
        Ok(e.clone())
    }
}
type Receipt = (blake3::Hash, Option<Result<Value, Error>>);
#[derive(Default)]
pub(super) struct Replay(Mutex<HashMap<(String, Uuid), Receipt>>);
impl Replay {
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
        let (_, r) = all.get_mut(&(op, id)).ok_or(Error::Conflict)?;
        *r = Some(v.clone());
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
        let s = Sessions::new();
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
