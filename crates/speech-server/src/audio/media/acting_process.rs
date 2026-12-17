//! Bounded wait for an owned acting media process. No pipes (even to an
//! inherited descendant), and never publish output on a failed wait.
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(10);
const REAP_GRACE: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(super) enum Cause {
    Refused(String),
    Spawn,
    Exit(Option<i32>),
    Wait,
    Timeout,
}

#[derive(Debug)]
pub(super) struct Failure {
    pub(super) cause: Cause,
    pub(super) pid: Option<u32>,
    pub(super) reaped: bool,
}

fn kill_and_reap(child: &mut Child) -> bool {
    let _ = child.kill();
    let until = Instant::now() + REAP_GRACE;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() < until => std::thread::sleep(POLL),
            _ => return false,
        }
    }
}

pub(super) fn run<G>(
    command: &mut Command,
    timeout: Duration,
    live: impl Fn() -> Result<(), String>,
    track: impl FnOnce(u32) -> G,
) -> Result<u32, Failure> {
    let early = |cause| Failure {
        cause,
        pid: None,
        reaped: true,
    };
    live().map_err(|reason| early(Cause::Refused(reason)))?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .filter(|deadline| Instant::now() < *deadline)
        .ok_or_else(|| early(Cause::Timeout))?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| early(Cause::Spawn))?;
    let pid = child.id();
    // Keep tracking alive until the owned handle is about to leave scope;
    // JobQueue's existing hook also handles a cancel racing attachment.
    let _owned = track(pid);
    loop {
        let stop = match live() {
            Err(reason) => Some(Cause::Refused(reason)),
            Ok(()) if Instant::now() >= deadline => Some(Cause::Timeout),
            Ok(()) => match child.try_wait() {
                Ok(Some(status)) => {
                    if Instant::now() >= deadline {
                        return Err(Failure {
                            cause: Cause::Timeout,
                            pid: Some(pid),
                            reaped: true,
                        });
                    }
                    if !status.success() {
                        return Err(Failure {
                            cause: Cause::Exit(status.code()),
                            pid: Some(pid),
                            reaped: true,
                        });
                    }
                    return live().map(|()| pid).map_err(|reason| Failure {
                        cause: Cause::Refused(reason),
                        pid: Some(pid),
                        reaped: true,
                    });
                }
                Ok(None) => None,
                Err(_) => Some(Cause::Wait),
            },
        };
        if let Some(cause) = stop {
            return Err(Failure {
                cause,
                pid: Some(pid),
                reaped: kill_and_reap(&mut child),
            });
        }
        std::thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const ENTRY: &str = "acting_process_fixture_child";

    fn child(mode: &str, out: &Path, signal: &Path) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([ENTRY, "--ignored", "--nocapture", "--test-threads=1"])
            .env("ACTING_PROCESS_FIXTURE_MODE", mode)
            .env("ACTING_PROCESS_FIXTURE_OUT", out)
            .env("ACTING_PROCESS_FIXTURE_SIGNAL", signal);
        command
    }

    #[test]
    #[ignore = "Owned local child actor for the acting subprocess unit tests"]
    fn acting_process_fixture_child() {
        let mode = std::env::var("ACTING_PROCESS_FIXTURE_MODE").unwrap();
        let out = PathBuf::from(std::env::var_os("ACTING_PROCESS_FIXTURE_OUT").unwrap());
        let signal = PathBuf::from(std::env::var_os("ACTING_PROCESS_FIXTURE_SIGNAL").unwrap());
        match mode.as_str() {
            "success" | "bad" | "stall" => {
                fs::write(&out, b"synthetic stage").unwrap();
                fs::write(&signal, b"ready").unwrap();
                match mode.as_str() {
                    "bad" => std::process::exit(23),
                    "stall" => std::thread::sleep(Duration::from_secs(20)),
                    _ => {}
                }
            }
            "descendant" => {
                // Explicitly inherit the supposed output handles. The real
                // runner attaches NUL, so there is no pipe to keep alive.
                let _descendant = child("hold_handles", &out, &signal).spawn().unwrap();
                fs::write(out, b"synthetic stage").unwrap();
            }
            "hold_handles" => {
                std::thread::sleep(Duration::from_secs(2));
                fs::write(signal, b"descendant finished").unwrap();
            }
            _ => panic!("unexpected child fixture"),
        }
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static ID: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "speech-acting-process-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn staged(
            &self,
            mode: &str,
            timeout: Duration,
            live: impl Fn() -> Result<(), String>,
        ) -> Result<u32, Failure> {
            let stage = self.0.join("candidate.tmp");
            let published = self.0.join("candidate");
            let signal = self.0.join("signal");
            let result = run(&mut child(mode, &stage, &signal), timeout, live, |_| ());
            // Mirror write_with's ordering: only success publishes; failures
            // best-effort remove their own temporary name.
            if result.is_ok() {
                fs::rename(stage, published).unwrap();
            } else if stage.exists() {
                fs::remove_file(stage).unwrap();
            }
            result
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in ["candidate.tmp", "candidate", "signal"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn success_publishes_only_after_zero_exit_nonzero_discards_staging() {
        let good = Fixture::new();
        assert!(good
            .staged("success", Duration::from_secs(8), || Ok(()))
            .is_ok());
        assert_eq!(
            fs::read(good.0.join("candidate")).unwrap(),
            b"synthetic stage"
        );
        let bad = Fixture::new();
        let failure = bad
            .staged("bad", Duration::from_secs(8), || Ok(()))
            .unwrap_err();
        assert!(matches!(failure.cause, Cause::Exit(Some(23))));
        assert!(failure.reaped && failure.pid.is_some());
        assert!(bad.0.join("signal").is_file());
        assert!(!bad.0.join("candidate").exists() && !bad.0.join("candidate.tmp").exists());
    }

    #[test]
    fn timeout_after_staged_write_reaps_without_publication() {
        let fixture = Fixture::new();
        let failure = fixture
            .staged("stall", Duration::from_secs(3), || Ok(()))
            .unwrap_err();
        assert!(matches!(failure.cause, Cause::Timeout));
        assert!(failure.reaped && failure.pid.is_some());
        assert!(
            fixture.0.join("signal").is_file(),
            "must reach staging before timeout"
        );
        assert!(!fixture.0.join("candidate").exists() && !fixture.0.join("candidate.tmp").exists());
    }

    #[test]
    fn cancellation_before_launch_and_during_staging_retains_exact_reason() {
        let fixture = Fixture::new();
        let cancelled = || Err("cancelled_exact".to_string());
        let failure = fixture
            .staged("stall", Duration::from_secs(8), cancelled)
            .unwrap_err();
        assert!(matches!(failure.cause, Cause::Refused(ref why) if why == "cancelled_exact"));
        assert!(failure.pid.is_none() && !fixture.0.join("signal").exists());
        let failure = fixture
            .staged("stall", Duration::from_secs(8), || {
                if fixture.0.join("signal").is_file() {
                    cancelled()
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert!(matches!(failure.cause, Cause::Refused(ref why) if why == "cancelled_exact"));
        assert!(failure.reaped && failure.pid.is_some());
        assert!(!fixture.0.join("candidate").exists() && !fixture.0.join("candidate.tmp").exists());
    }

    #[test]
    fn inherited_descendant_stdio_does_not_delay_observing_parent_exit() {
        let fixture = Fixture::new();
        assert!(fixture
            .staged("descendant", Duration::from_secs(8), || Ok(()))
            .is_ok());
        let signal = fixture.0.join("signal");
        let before_completion = !signal.exists();
        // Let only this known short-lived child finish its standalone fixture
        // before removing its directory, even if the assertion fails.
        let until = Instant::now() + Duration::from_secs(8);
        while !signal.is_file() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            signal.is_file(),
            "bounded fixture descendant did not complete"
        );
        assert!(
            before_completion,
            "parent wait incorrectly depended on descendant stdio"
        );
    }
}
