//! Both builds use the real OS loader and our actual C ABI wrapper, not a mock of the wrapper.
use drama::{DramaEngine, DramaError, Params};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(exports_setter: bool) -> (Fixture, PathBuf) {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "drama-ffi-{}-{unique}-{}",
        std::process::id(),
        exports_setter
    ));
    std::fs::create_dir(&root).unwrap();
    let dir = Fixture(root);
    let dll = dir.0.join(format!(
        "{}mock_drama{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let mut cc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    cc.current_dir(&dir.0).args([
        "--edition=2021",
        "--crate-name",
        "mock_drama",
        "--crate-type",
        "cdylib",
    ]);
    if exports_setter {
        cc.args(["--cfg", "has_setter"]);
    }
    let out = cc
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native_fixture/mock.rs"))
        .arg("-o")
        .arg(&dll)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (dir, dll)
}
fn build(path: &Path, dir: &str, mode: Option<bool>) -> Result<DramaEngine, DramaError> {
    DramaEngine::load_limited_with_ipa(path, &[], Path::new(dir), 64, 0, mode)
}
fn say(e: &DramaEngine) -> Result<Vec<f32>, DramaError> {
    e.speak("probe", Path::new("ref.wav"), "ref", &Params::default())
}
fn count(lib: &libloading::Library, sym: &[u8]) -> usize {
    // SAFETY: both named test-only fixture symbols are no-argument, usize-returning C exports.
    unsafe { lib.get::<unsafe extern "C" fn() -> usize>(sym).unwrap()() }
}
#[test]
fn old_build_rejects_the_opt_in_before_weights_but_still_renders_normally() {
    let (_dir, dll) = fixture(false);
    // SAFETY: trusted test cdylib generated from our fixed local source above.
    let inspect = unsafe { libloading::Library::new(&dll) }.unwrap();
    for mode in [false, true] {
        assert!(matches!(
            build(&dll, "good", Some(mode)),
            Err(DramaError::MissingIpaExport)
        ));
    }
    assert_eq!(count(&inspect, b"fixture_loaded"), 0);
    let ordinary = build(&dll, "good", None).unwrap();
    assert_eq!(ordinary.ipa_mode(), None);
    assert_eq!(say(&ordinary).unwrap(), [1.]);
    drop(ordinary);
    assert_eq!(count(&inspect, b"fixture_freed"), 1);
}
#[test]
fn new_build_isolates_handles_cancellation_and_failed_setter() {
    let (_dir, dll) = fixture(true);
    let inspect = unsafe { libloading::Library::new(&dll) }.unwrap();
    assert!(
        matches!(build(&dll,"bad-setter",Some(true)),Err(DramaError::Engine(e)) if e=="test setter failed")
    );
    assert_eq!(count(&inspect, b"fixture_freed"), 1);
    let plain = build(&dll, "good", None).unwrap();
    let off = build(&dll, "good", Some(false)).unwrap();
    let on = build(&dll, "good", Some(true)).unwrap();
    assert_eq!(
        [plain.ipa_mode(), off.ipa_mode(), on.ipa_mode()],
        [None, Some(false), Some(true)]
    );
    assert_eq!(say(&on).unwrap(), [2.]);
    on.cancel();
    assert_eq!(say(&off).unwrap(), [1.]);
    assert!(matches!(say(&on), Err(DramaError::Cancelled)));
    assert_eq!(say(&plain).unwrap(), [1.]);
    assert_eq!(say(&on).unwrap(), [2.]);
    drop((off, on, plain));
    assert_eq!(count(&inspect, b"fixture_loaded"), 4);
    assert_eq!(count(&inspect, b"fixture_freed"), 4);
}
