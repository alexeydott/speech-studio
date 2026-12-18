//! Optional, read-only orthographic evidence for one saved Russian selection.
//! Neither dictionary is a Russian IPA renderer or a context model.

pub(in crate::speech::ipa_annotations) mod local_file;

use super::*;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use speech_ipa_proposal::stress_ru::{self, Reading, StressRu};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Take},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
};
use unicode_normalization::UnicodeNormalization;

const VOWELS: &str = "аеёиоуыэюя";
const ACUTE: char = '\u{0301}';
const WORD_LIMIT: usize = 96;
const MAX_EXPANDED: u64 = 4 * 1024 * 1024;
const WINDOW: Duration = Duration::from_secs(3);
const CHECK_CANCEL: Duration = Duration::from_millis(25);
const RUACCENT_VERSION: &str = "b78ae5ea1e62beaf138bed1865cd8c3b0b5ca855";
pub(in crate::speech::ipa_annotations) const RUACCENT_HOMO: Pin = Pin {
    id: "ruaccent_homographs",
    relative: "ruaccent/dictionary/omographs.json.gz",
    version: RUACCENT_VERSION,
    sha256: "04a9e81c68d65f65ba493fe0110f99e79087548c2beeec3032e2b66e28706f36",
    bytes: 219_047,
    license: "MIT",
};
pub(in crate::speech::ipa_annotations) const RUACCENT_YO: Pin = Pin {
    id: "ruaccent_yo_homographs",
    relative: "ruaccent/dictionary/yo_homographs.json.gz",
    version: RUACCENT_VERSION,
    sha256: "c4ee777bbbab87f9eac838f370ad92974e079d02b21903e480c54b5f0c8c60d1",
    bytes: 5_747,
    license: "MIT",
};
const STRESS_RU: Pin = Pin {
    id: stress_ru::SOURCE,
    relative: stress_ru::MODELS_REL,
    version: stress_ru::VERSION,
    sha256: stress_ru::SHA256,
    bytes: stress_ru::BYTES as u64,
    license: stress_ru::LICENSE,
};

pub(in crate::speech::ipa_annotations) struct Pin {
    id: &'static str,
    pub(in crate::speech::ipa_annotations) relative: &'static str,
    version: &'static str,
    pub(in crate::speech::ipa_annotations) sha256: &'static str,
    pub(in crate::speech::ipa_annotations) bytes: u64,
    pub(in crate::speech::ipa_annotations) license: &'static str,
}

impl Pin {
    fn info(&self, status: &str) -> Value {
        json!({"id":self.id,"version":self.version,"sha256":self.sha256,"license":self.license,"status":status})
    }
}

/// Revisions and consent are rechecked while reading. A GUI disconnect also
/// releases its async read request; no background download is started.
#[derive(Default)]
pub(super) struct CancelOnDrop(Arc<AtomicBool>);

impl CancelOnDrop {
    pub(super) fn signal(&self) -> impl Fn() -> bool + Send + 'static {
        let flag = self.0.clone();
        move || !flag.load(Ordering::Relaxed)
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Lease<'a> {
    deadline: Instant,
    current: &'a dyn Fn() -> bool,
}

impl Lease<'_> {
    fn live(&self) -> bool {
        Instant::now() < self.deadline && (self.current)()
    }
}

fn bounded(mut reader: Take<impl Read>, capacity: usize, lease: &Lease<'_>) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(capacity);
    let mut chunk = [0u8; 32 * 1024];
    while lease.live() {
        let read = reader.read(&mut chunk).ok()?;
        if read == 0 {
            return lease.live().then_some(bytes);
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    None
}

fn verified(path: &Path, spec: &Pin, lease: &Lease<'_>) -> Option<Vec<u8>> {
    let file = local_file::open(path, &|| lease.live())?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() != spec.bytes {
        return None;
    }
    let bytes = bounded(file.take(spec.bytes + 1), spec.bytes as usize, lease)?;
    // Parse the exact verified in-memory bytes, not a reopening of the path
    // (no TOCTOU between the file checked and the file interpreted).
    (bytes.len() as u64 == spec.bytes
        && Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            == spec.sha256
        && lease.live())
    .then_some(bytes)
}

fn load_gzip<T: serde::de::DeserializeOwned>(
    path: &Path,
    spec: &Pin,
    lease: &Lease<'_>,
) -> Option<T> {
    let zipped = verified(path, spec, lease)?;
    let json = bounded(
        GzDecoder::new(zipped.as_slice()).take(MAX_EXPANDED + 1),
        spec.bytes as usize,
        lease,
    )?;
    if json.len() as u64 > MAX_EXPANDED {
        return None;
    }
    let parsed = serde_json::from_slice(&json).ok()?;
    lease.live().then_some(parsed)
}

type Homographs = HashMap<String, Vec<String>>;
type YoHomographs = HashMap<String, String>;

#[derive(Default)]
pub(super) struct Lexicons {
    stress: Option<StressRu>,
    homographs: Option<Homographs>,
    yo: Option<YoHomographs>,
}

// One optional reader process-wide, with no queue. Lock the slot before
// starting the helper. Do not hand it back when the waiting request times out:
// synchronous filesystem operations may remain blocked on a local disk.
static LOAD: LazyLock<Arc<AtomicBool>> = LazyLock::new(Default::default);

struct ReadSlot(Arc<AtomicBool>);

impl ReadSlot {
    fn take(held: &Arc<AtomicBool>) -> Option<Self> {
        held.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(Self(held.clone()))
    }
}

impl Drop for ReadSlot {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ReadResult<T> {
    Available(T),
    Unavailable,
    Busy,
}

/// Project work already runs off the async executor. Have that caller wait
/// only for the short optional deadline, even if a local syscall is stuck.
/// The helper leases its slot until I/O actually ends; never spawn a second
/// reader just because a request cancelled or stopped waiting for it.
fn read_optional<T: Send + 'static>(
    held: &Arc<AtomicBool>,
    window: Duration,
    current: &dyn Fn() -> bool,
    read: impl FnOnce(&Lease<'_>) -> T + Send + 'static,
) -> ReadResult<T> {
    if !current() {
        return ReadResult::Unavailable;
    }
    let Some(slot) = ReadSlot::take(held) else {
        return ReadResult::Busy;
    };
    let deadline = Instant::now() + window;
    let cancel = CancelOnDrop::default();
    let alive = cancel.signal();
    let (send, receive) = mpsc::sync_channel(1);
    let start = std::thread::Builder::new()
        .name("speech-stress-dictionary".into())
        .spawn(move || {
            let result = read(&Lease {
                deadline,
                current: &alive,
            });
            // Only the worker releases the slot. At this point no more I/O can
            // use it. A dropped receiver discards late data, rather than caching it.
            drop(slot);
            let _ = send.send(result);
        });
    if start.is_err() {
        return ReadResult::Unavailable;
    }
    // Drop's cancellation flag is read cooperatively by the worker between
    // operations. The caller doesn't join a blocked synchronous kernel call.
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return ReadResult::Unavailable;
        };
        if !current() {
            return ReadResult::Unavailable;
        }
        match receive.recv_timeout(remaining.min(CHECK_CANCEL)) {
            Ok(value) if Instant::now() < deadline && current() => {
                return ReadResult::Available(value)
            }
            Err(RecvTimeoutError::Timeout) => {}
            _ => return ReadResult::Unavailable,
        }
    }
}

/// Optional settings audits share the reader budget rather than introducing
/// a second unbounded native lookup if the local disk itself is stalled.
pub(in crate::speech::ipa_annotations) fn bounded_disk<T: Send + 'static>(
    read: impl FnOnce(&dyn Fn() -> bool) -> T + Send + 'static,
) -> Option<T> {
    if !cfg!(windows) {
        return None;
    }
    match read_optional(&LOAD, WINDOW, &|| true, move |lease| read(&|| lease.live())) {
        ReadResult::Available(value) => Some(value),
        _ => None,
    }
}

impl Lexicons {
    pub(super) fn load(
        models: &Path,
        requested: bool,
        has_words: bool,
        current: &dyn Fn() -> bool,
    ) -> (Self, Value) {
        let without = |status| {
            (
                Self::default(),
                json!([
                    STRESS_RU.info(status),
                    RUACCENT_HOMO.info(status),
                    RUACCENT_YO.info(status)
                ]),
            )
        };
        if !requested {
            return without("not_requested");
        }
        if !has_words {
            return without("no_unmarked_words");
        }
        if !cfg!(windows) {
            return without("unavailable");
        }
        let models = models.to_owned();
        let loaded = match read_optional(&LOAD, WINDOW, current, move |lease| {
            Self::read(
                &models.join(STRESS_RU.relative),
                &models.join(RUACCENT_HOMO.relative),
                &models.join(RUACCENT_YO.relative),
                lease,
            )
        }) {
            ReadResult::Available(loaded) => loaded,
            ReadResult::Unavailable => return without("unavailable"),
            ReadResult::Busy => return without("busy"),
        };
        let state = |open| if open { "available" } else { "unavailable" };
        let statuses = json!([
            STRESS_RU.info(state(loaded.stress.is_some())),
            RUACCENT_HOMO.info(state(loaded.homographs.is_some())),
            RUACCENT_YO.info(state(loaded.yo.is_some())),
        ]);
        (loaded, statuses)
    }

    fn read(stress: &Path, homographs: &Path, yo: &Path, lease: &Lease<'_>) -> Self {
        Self {
            stress: verified(stress, &STRESS_RU, lease).and_then(StressRu::from_verified_image),
            homographs: load_gzip(homographs, &RUACCENT_HOMO, lease),
            yo: load_gzip(yo, &RUACCENT_YO, lease),
        }
    }

    fn review(
        &self,
        bare: &str,
        audited: &[usize],
    ) -> (BTreeMap<Reading, Vec<&'static str>>, bool) {
        let mut variants = BTreeMap::<Reading, Vec<&'static str>>::new();
        let mut include = |reading, origin| {
            let seen = variants.entry(reading).or_default();
            if !seen.contains(&origin) {
                seen.push(origin);
            }
        };
        if let Some(pack) = &self.stress {
            for reading in pack.evidence(bare) {
                include(reading, STRESS_RU.id);
            }
        }
        let mut known_ambiguous = audited.len() > 1;
        if known_ambiguous {
            for &vowel in audited {
                include(
                    Reading {
                        vowel: Some(vowel),
                        yo: vec![],
                    },
                    "audited_word",
                );
            }
        }
        let mut has_plain_variant = false;
        if let Some(raw) = self.homographs.as_ref().and_then(|words| words.get(bare)) {
            known_ambiguous = true;
            // A known ambiguous word stays unresolved even if some readings
            // are malformed or the other file carries only one option.
            for value in raw.iter().take(8) {
                if let Some(reading) = orthographic_variant(bare, value) {
                    has_plain_variant |= reading.yo.is_empty();
                    include(reading, RUACCENT_HOMO.id);
                }
            }
        }
        if let Some(raw) = self.yo.as_ref().and_then(|words| words.get(bare)) {
            known_ambiguous = true;
            if let Some(reading) = orthographic_variant(bare, raw).filter(|r| !r.yo.is_empty()) {
                // This table can attest е/ё without explicitly specifying an
                // ordinal. Do not infer an independent lexical stress for it.
                include(reading, RUACCENT_YO.id);
                if !has_plain_variant {
                    include(Reading::default(), RUACCENT_YO.id);
                }
            }
        }
        (variants, known_ambiguous)
    }
}

fn ru(c: char) -> bool {
    ('а'..='я').contains(&c) || c == 'ё'
}

fn vowel(c: char) -> bool {
    VOWELS.contains(c)
}

fn fold(text: &str) -> String {
    text.nfc().flat_map(char::to_lowercase).nfc().collect()
}

fn bare(source: &str) -> Option<String> {
    if source.is_empty() || source.len() > WORD_LIMIT {
        return None;
    }
    let key = fold(source);
    // No normalization of ё, no punctuation in raw keys, no compound joins.
    (key.chars().all(|c| ('а'..='я').contains(&c)) && key.chars().any(vowel)).then_some(key)
}

fn orthographic_variant(bare: &str, reading: &str) -> Option<Reading> {
    let source = fold(reading);
    let mut spelling = String::new();
    let mut result = Reading::default();
    let mut count = 0;
    let mut plus = false;
    for c in source.chars() {
        if c == '+' && !plus && result.vowel.is_none() {
            plus = true;
            continue;
        }
        if !ru(c) || plus && !vowel(c) {
            return None;
        }
        if plus {
            result.vowel = Some(count);
            plus = false;
        }
        if c == 'ё' {
            result.yo.push(count);
        }
        spelling.push(if c == 'ё' { 'е' } else { c });
        count += usize::from(vowel(c));
    }
    (!plus && spelling == bare && (result.vowel.is_some() || !result.yo.is_empty()))
        .then_some(result)
}

fn spell(word: &str, reading: &Reading) -> String {
    let mut out = String::new();
    let mut n = 0;
    for c in word.nfc() {
        if c.to_lowercase().any(vowel) {
            if reading.yo.contains(&n) && matches!(c, 'е' | 'Е') {
                out.push(if c.is_uppercase() { 'Ё' } else { 'ё' });
            } else {
                out.push(c);
                if Some(n) == reading.vowel {
                    out.push(ACUTE);
                }
            }
            n += 1;
        } else {
            out.push(c);
        }
    }
    out
}

fn authored_marks(word: &str, choice: Option<usize>) -> Option<Value> {
    if word.len() > WORD_LIMIT {
        return None;
    }
    let mut written = Vec::new();
    let mut yo = Vec::new();
    let mut count = 0;
    let mut last_vowel = false;
    let mut plus = false;
    for c in fold(word).chars() {
        if c == '+' && !plus {
            plus = true;
            last_vowel = false;
            continue;
        }
        if plus {
            if !vowel(c) {
                return None;
            }
            written.push(count);
            plus = false;
        }
        if c == ACUTE && last_vowel {
            written.push(count - 1);
            last_vowel = false;
        } else if matches!(c, '-' | '\u{2010}' | '\u{2011}' | '\u{00ad}') {
            last_vowel = false;
        } else if ru(c) {
            if c == 'ё' {
                yo.push(count);
            }
            last_vowel = vowel(c);
            count += usize::from(last_vowel);
        } else {
            return None;
        }
    }
    let choice = choice.filter(|&v| v < count);
    if plus || written.is_empty() && yo.is_empty() && choice.is_none() {
        return None;
    }
    written.sort_unstable();
    written.dedup();
    Some(json!({"status":"manual","written_vowels":written,"yo_vowels":yo,"chosen_vowel":choice}))
}

fn eligible(piece: &speech_ipa_proposal::Piece<'_>) -> bool {
    matches!(
        piece.kind,
        KindOfPiece::NeedsStress { .. }
            | KindOfPiece::ReadManually(Review::OutsideAuditedVocabulary)
    )
}

pub(super) fn has_words(pieces: &[speech_ipa_proposal::Piece<'_>]) -> bool {
    pieces
        .iter()
        .any(|piece| eligible(piece) && bare(piece.original).is_some())
}

pub(super) fn hint(
    lexicons: &Lexicons,
    piece: &speech_ipa_proposal::Piece<'_>,
    choice: Option<usize>,
) -> Option<Value> {
    if matches!(
        piece.kind,
        KindOfPiece::Gap | KindOfPiece::ProtectedAuthorReading
    ) {
        return None;
    }
    if let Some(manual) = authored_marks(piece.original, choice) {
        return Some(manual);
    }
    if !eligible(piece) {
        return None;
    }
    let key = bare(piece.original)?;
    let audited = match &piece.kind {
        KindOfPiece::NeedsStress { vowel_choices } => vowel_choices.as_slice(),
        _ => &[],
    };
    let (variants, known_ambiguous) = lexicons.review(&key, audited);
    let status = match variants.len() {
        0 => "unknown",
        1 if known_ambiguous => "unknown",
        1 => "proposed",
        _ => "alternatives",
    };
    Some(
        json!({"status":status,"candidates":variants.into_iter().map(|(reading,sources)|json!({
        "display":spell(piece.original,&reading),"vowel":reading.vowel,"yo_vowels":reading.yo,"sources":sources
    })).collect::<Vec<_>>() }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::fs;

    #[test]
    fn a_blocked_reader_times_out_without_blocking_base_preview_or_starting_a_second_reader() {
        let slot = Arc::new(AtomicBool::new(false));
        let runner_slot = slot.clone();
        let (entered_tx, entered_rx) = mpsc::sync_channel(0);
        let (unblock_tx, unblock_rx) = mpsc::sync_channel(0);
        let (returned_tx, returned_rx) = mpsc::channel();
        let runner = std::thread::spawn(move || {
            let output = read_optional(
                &runner_slot,
                Duration::from_millis(500),
                &|| true,
                move |lease| {
                    entered_tx.send(()).unwrap();
                    unblock_rx.recv().unwrap(); // model an uninterruptible native read
                    assert!(!lease.live());
                    123
                },
            );
            returned_tx.send(output).unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        // The optional response is abandoned even though its reader is still
        // waiting to be unblocked; fallback is immediate for further requests.
        assert_eq!(
            returned_rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            ReadResult::Unavailable
        );
        assert!(slot.load(Ordering::Acquire));
        assert_eq!(
            read_optional(&slot, WINDOW, &|| true, |_| -> u8 {
                panic!("a second reader would bypass the slot")
            }),
            ReadResult::Busy
        );
        unblock_tx.send(()).unwrap();
        runner.join().unwrap();
        let wait_until = Instant::now() + Duration::from_secs(3);
        while slot.load(Ordering::Acquire) && Instant::now() < wait_until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            read_optional(&slot, WINDOW, &|| true, |_| 7),
            ReadResult::Available(7)
        );
        assert_eq!(
            read_optional(&slot, WINDOW, &|| false, |_| -> u8 {
                panic!("a cancelled request would read")
            }),
            ReadResult::Unavailable
        );
    }

    #[test]
    fn read_only_specs_match_installed_ruaccent_registry() {
        let manifest = speech_setup::manifest();
        let component = manifest
            .iter()
            .find(|entry| entry.id == "ruaccent")
            .unwrap();
        for pin in [RUACCENT_HOMO, RUACCENT_YO] {
            let path = format!("models/{}", pin.relative);
            let file = component
                .files
                .iter()
                .find(|file| file.dest_rel == path)
                .unwrap();
            assert_eq!((file.size, file.sha256), (pin.bytes, pin.sha256));
            assert!(file.url.contains(RUACCENT_VERSION));
        }
    }

    #[cfg(windows)]
    #[test]
    fn pins_refuse_bad_size_digest_and_cancel_before_parsing() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("data");
        fs::write(&path, b"abc").unwrap();
        let mut pin = Pin {
            id: "test",
            relative: "",
            version: "",
            license: "",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let live = Lease {
            deadline: Instant::now() + WINDOW,
            current: &|| true,
        };
        assert_eq!(verified(&path, &pin, &live).unwrap(), b"abc");
        pin.bytes = 2;
        assert!(verified(&path, &pin, &live).is_none());
        pin.bytes = 3;
        fs::write(&path, b"abd").unwrap();
        assert!(verified(&path, &pin, &live).is_none());
        fs::write(&path, b"abc").unwrap();
        let stopped = Lease {
            deadline: Instant::now() + WINDOW,
            current: &|| false,
        };
        assert!(verified(&path, &pin, &stopped).is_none());
    }

    #[test]
    fn alternatives_do_not_normalize_the_authors_yo_or_rank_ambiguous_readings() {
        let lexicons = Lexicons {
            homographs: Some(HashMap::from([
                ("мука".into(), vec!["м+ука".into(), "мук+а".into()]),
                ("муку".into(), vec!["м+уку".into(), "мук+у".into()]),
                ("замок".into(), vec!["з+амок".into(), "зам+ок".into()]),
                ("стекла".into(), vec!["ст+екла".into(), "стекл+а".into()]),
            ])),
            yo: Some(HashMap::from([("стекла".into(), "стёкла".into())])),
            ..Lexicons::default()
        };
        for (key, wanted) in [
            ("мука", vec!["му́ка", "мука́"]),
            ("муку", vec!["му́ку", "муку́"]),
            ("замок", vec!["за́мок", "замо́к"]),
            ("стекла", vec!["стекла́", "стёкла"]),
        ] {
            let (readings, ambiguous) = lexicons.review(key, &[]);
            assert!(ambiguous);
            let whats: Vec<_> = readings.keys().map(|r| spell(key, r)).collect();
            for answer in wanted {
                assert!(whats.iter().any(|v| v == answer), "{key}: {whats:?}");
            }
        }
        assert!(orthographic_variant("стекла", "ст+ёкло").is_none());
        assert!(orthographic_variant("стекла", "сто+кла").is_none());
        assert!(orthographic_variant("замок", "зам+ок+").is_none());
        assert_eq!(
            orthographic_variant("стекла", "стёкла"),
            Some(Reading {
                vowel: None,
                yo: vec![0]
            })
        );
        assert_eq!(
            spell(
                "СТЕКЛА",
                &Reading {
                    vowel: Some(0),
                    yo: vec![0]
                }
            ),
            "СТЁКЛА"
        );
        for word in ["свётло-зелёный", "чёрно-б+ёлый", "м+ука́", "С++", "замок"]
        {
            let info = authored_marks(word, None);
            if matches!(word, "С++" | "замок") {
                assert!(info.is_none());
            } else {
                assert_eq!(info.unwrap()["status"], "manual");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "read only the three already installed, pinned data packs; requires exact explicitly allowed paths"]
    fn optional_real_verified_local_packs_return_unranked_evidence() {
        let path = |name| std::path::PathBuf::from(std::env::var_os(name).unwrap());
        let start = Instant::now();
        let ReadResult::Available(db) = read_optional(&LOAD, WINDOW, &|| true, move |lease| {
            Lexicons::read(
                &path("SPEECH_TEST_STRESS_UCD"),
                &path("SPEECH_TEST_OMOGRAPHS"),
                &path("SPEECH_TEST_YO_HOMOGRAPHS"),
                lease,
            )
        }) else {
            panic!("pinned three-pack lookup exceeded its worker deadline");
        };
        assert!(db.stress.is_some() && db.homographs.is_some() && db.yo.is_some());
        let stress = db.stress.as_ref().unwrap();
        assert_eq!(stress.evidence("замок").len(), 1);
        assert_eq!(stress.evidence("муку").len(), 1);
        for (key, wanted) in [
            ("замок", ["за́мок", "замо́к"]),
            ("муку", ["му́ку", "муку́"]),
            ("стекла", ["стёкла", "стекла́"]),
        ] {
            let (rows, ambiguous) = db.review(key, &[]);
            assert!(ambiguous);
            let displayed: Vec<_> = rows.keys().map(|reading| spell(key, reading)).collect();
            for answer in wanted {
                assert!(
                    displayed.iter().any(|seen| seen == answer),
                    "{key}: {displayed:?}"
                );
            }
            assert!(rows
                .values()
                .any(|sources| sources.contains(&RUACCENT_HOMO.id)));
        }
        println!(
            "verified and parsed three pinned files in {} ms",
            start.elapsed().as_millis()
        );
    }
}
