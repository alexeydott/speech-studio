//! Audited identities for controlled Windows Drama trials. Recognition here
//! grants neither permission to download a file nor to load unchecked bytes.
use super::{Extract, FileSpec, WINDOWS_DRAMA_ENGINE_REL};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    pub bytes: u64,
    pub sha256: &'static str,
    pub phoneme_trials: bool,
}

pub const DOT_1: Build = Build {
    bytes: 32_099_328,
    sha256: "eedb63c735e99596c18437291bd31434a6f703a374f0d735271890e92f16bbfd",
    phoneme_trials: false,
};

/// Historical local build: retain previously recorded opt-in comparisons.
/// Never substitute it for the published installer component.
pub const AUDITED_LOCAL: Build = Build {
    bytes: 41_653_760,
    sha256: "a62d813270a142a70587421ccc41c2c84a36f53e08c30994a42a29ae3f7a9a75",
    phoneme_trials: true,
};

/// Windows CI release artifact from the maintained fork. Attestation covers
/// opt-in Russian phoneme and Mandarin pinyin transport, not acoustic correctness.
pub const DOT_032_1: Build = Build {
    bytes: 41_656_832,
    sha256: "969db55ebbe497848cbcc04280ceb8b505d68d7b16000819b63fd2bb912a7a94",
    phoneme_trials: true,
};

pub const AUDITED: &[Build] = &[DOT_1, AUDITED_LOCAL, DOT_032_1];

// Set these only from a published, independently reviewed release.
pub const DOWNLOAD: FileSpec = FileSpec {
    url: "https://github.com/alexeydott/drama-rs/releases/download/engine-0.3.2-dot.1/drama_engine.dll",
    dest_rel: WINDOWS_DRAMA_ENGINE_REL,
    size: DOT_032_1.bytes,
    sha256: DOT_032_1.sha256,
    extract: Extract::None,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn downloadable_runtime_has_an_exact_audited_identity_and_is_not_the_local_trial() {
        let matching: Vec<_> = AUDITED
            .iter()
            .filter(|b| b.bytes == DOWNLOAD.size && b.sha256 == DOWNLOAD.sha256)
            .collect();
        assert_eq!(matching, [&DOT_032_1]);
        assert!(matching[0].phoneme_trials);
        assert_ne!(DOWNLOAD.sha256, AUDITED_LOCAL.sha256);
        assert!(DOWNLOAD
            .url
            .starts_with("https://github.com/alexeydott/drama-rs/releases/download/"));
        assert_eq!(DOWNLOAD.dest_rel, WINDOWS_DRAMA_ENGINE_REL);
    }
}
