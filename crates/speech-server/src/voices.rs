mod api;
pub(crate) mod fx;
mod jobs;
mod library;
pub(crate) mod namespace;
mod profiles;
pub(crate) mod record;
pub(crate) mod ref_pick;
mod ref_selection;
mod reference;
mod transfer;
pub(crate) mod zip_plan;
pub(crate) use api::export_zip_with_limits;

pub(crate) use library::{audio_path, check_name, rename};
pub(crate) use reference::{fixed_reference,prepare_reference};

pub(crate) use jobs::{ensure_words, transcribe_in, VoicePaths};

pub(crate) use library::{
    publish_recording, default_voice, guess_card, import_audio_with_reading, level_voice, list, read_card, read_transcript, sanitize, write_card, Voice, VoiceCard,
    AGES, GENDERS,
};

#[cfg(test)]
pub(crate) use library::{write_transcript, write_words};

pub(crate) mod http {
    #[cfg(test)]
    pub(crate) use super::api::export_zip;
    pub(crate) use super::api::{
        asr_options, clean, delete, denoise, design, design_keep, design_sample, enqueue, export, import,
        import_zip_route, level, list, listing, photo, ref_apply, ref_candidates, ref_keep, ref_select, rename, restore, transfer, transfer_keep, transfer_reference, transfer_sample, sample, set_card, set_photo, set_transcript,
        transcribe,
    };
}

pub(crate) mod matching {
    pub(crate) use super::profiles::{forget, listing, matches, remember, Paths, Speaker, MAX_SECS, MIN_SECS};
}

pub(crate) use library::{checked_audio_path, portable_voice_identity, reference_snapshot, require_visible_voice, synthesis_identity, ReferenceSnapshot};
#[cfg(test)]
pub(crate) use library::{get, read_words};
