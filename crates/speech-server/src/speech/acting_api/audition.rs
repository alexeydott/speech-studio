//! Private result store; never serialize a session review, bytes or take number into a job.
use super::*;
use axum::body::Bytes;

struct Ready {
    id: Uuid,
    audio: Bytes,
}

pub(super) struct CandidateLease {
    scope: Scope,
    pub block: String,
    pub plan: String,
    review: Arc<AtomicBool>,
    source: Box<dyn Fn() -> bool + Send + Sync>,
}

impl CandidateLease {
    pub fn new(
        scope: Scope,
        block: String,
        plan: String,
        review: Arc<AtomicBool>,
        source: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            scope,
            block,
            plan,
            review,
            source: Box::new(source),
        }
    }

    fn live(&self, scope: &Scope) -> Result<(), Error> {
        if self.scope != *scope || !self.review.load(Ordering::Acquire) {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub fn verify(&self, scope: &Scope) -> Result<(), Error> {
        self.live(scope)?;
        if !(self.source)() {
            return Err(Error::Conflict);
        }
        self.live(scope)
    }
}

#[derive(Default)]
pub(super) struct Slot {
    lease: Option<Arc<CandidateLease>>,
    consumed: bool,
    ready: Option<Ready>,
}

impl Slot {
    pub fn arm(&mut self, lease: CandidateLease) {
        *self = Self {
            lease: Some(Arc::new(lease)),
            ..Self::default()
        }
    }

    pub fn lookup(
        &self,
        scope: &Scope,
        block: &str,
        plan: Option<&str>,
    ) -> Result<Arc<CandidateLease>, Error> {
        let lease = self
            .lease
            .as_ref()
            .filter(|l| l.block == block && plan.is_none_or(|id| l.plan == id))
            .ok_or(Error::Conflict)?;
        lease.live(scope)?;
        Ok(lease.clone())
    }

    fn same(&self, scope: &Scope, lease: &Arc<CandidateLease>) -> Result<(), Error> {
        lease.live(scope)?;
        if !self.lease.as_ref().is_some_and(|l| Arc::ptr_eq(l, lease)) {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    pub fn consume(&mut self, scope: &Scope, lease: &Arc<CandidateLease>) -> Result<(), Error> {
        self.same(scope, lease)?;
        if self.consumed {
            return Err(Error::Conflict);
        }
        self.consumed = true;
        Ok(())
    }

    pub fn publish(
        &mut self,
        scope: &Scope,
        lease: &Arc<CandidateLease>,
        bytes: Vec<u8>,
    ) -> Result<Uuid, Error> {
        self.same(scope, lease)?;
        if !self.consumed || self.ready.is_some() {
            return Err(Error::Conflict);
        }
        if bytes.is_empty() || bytes.len() > crate::performance::capture::MAX_BYTES {
            return Err(Error::Invalid);
        }
        let id = Uuid::new_v4();
        self.ready = Some(Ready {
            id,
            audio: bytes.into(),
        });
        Ok(id)
    }

    fn get(&self, scope: &Scope, lease: &Arc<CandidateLease>, id: Uuid) -> Result<Bytes, Error> {
        self.same(scope, lease)?;
        self.ready
            .as_ref()
            .filter(|x| x.id == id)
            .map(|x| x.audio.clone())
            .ok_or(Error::Conflict)
    }
}

pub(super) fn listen(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Bytes, Error> {
    e.check()?;
    let bid = field(v, "block")?;
    let id = Uuid::parse_str(field(v, "audition_id")?).map_err(|_| Error::Invalid)?;
    current(st, s)?;
    let lease = e
        .audition
        .lock()
        .map_err(|_| Error::Busy)?
        .lookup(s, bid, None)?;
    let ticket = e
        .ticket
        .lock()
        .map_err(|_| Error::Busy)?
        .as_ref()
        .filter(|ticket| ticket.is_private_session() && ticket.plan.id == lease.plan)
        .cloned()
        .ok_or(Error::Conflict)?;
    ticket
        .verify_session_audition(&api::paths(st), &s.pid, bid)
        .map_err(plans::failure)?;
    e.check()?;
    e.audition
        .lock()
        .map_err(|_| Error::Busy)?
        .get(s, &lease, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            owner: Uuid::new_v4(),
            pid: "book".into(),
            expected_revision: 1,
        }
    }

    #[test]
    fn private_audition_guard_is_one_use_scoped_and_generation_bound() {
        let s = scope();
        let fresh = Arc::new(AtomicBool::new(true));
        let mut slot = Slot::default();
        slot.arm(CandidateLease::new(
            s.clone(),
            "b".into(),
            "p".into(),
            fresh.clone(),
            || true,
        ));
        let l = slot.lookup(&s, "b", Some("p")).unwrap();
        assert!(slot.lookup(&scope(), "b", Some("p")).is_err());
        assert!(slot.lookup(&s, "foreign", Some("p")).is_err());
        assert!(slot.publish(&s, &l, vec![1]).is_err());
        slot.consume(&s, &l).unwrap();
        assert!(slot.consume(&s, &l).is_err());
        let id = slot.publish(&s, &l, vec![42]).unwrap();
        assert_eq!(slot.get(&s, &l, id).unwrap().as_ref(), &[42]);
        assert!(slot.get(&s, &l, Uuid::new_v4()).is_err());
        fresh.store(false, Ordering::Release);
        assert!(slot.get(&s, &l, id).is_err());
        assert!(Slot::default().get(&s, &l, id).is_err());
    }

    #[test]
    fn source_replacement_and_rearming_cannot_restore_a_result() {
        let s = scope();
        let mut slot = Slot::default();
        let fresh = Arc::new(AtomicBool::new(true));
        slot.arm(CandidateLease::new(
            s.clone(),
            "b".into(),
            "p".into(),
            fresh.clone(),
            || false,
        ));
        let l = slot.lookup(&s, "b", None).unwrap();
        assert!(l.verify(&s).is_err());
        slot.consume(&s, &l).unwrap();
        slot.arm(CandidateLease::new(
            s.clone(),
            "b".into(),
            "p".into(),
            fresh,
            || true,
        ));
        assert!(slot.publish(&s, &l, vec![1]).is_err());
    }
}
