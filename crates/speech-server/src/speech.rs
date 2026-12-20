mod acx;
mod api;
pub(crate) mod archive_import;
mod auto_cast;
mod bench;
mod book_import;
pub(crate) mod book_operations;
mod book_rebuild;
pub(crate) mod corpus;
pub(crate) mod drama_ipa;
mod drama_ipa_provenance;
mod creation;
mod director;
mod director_api;
pub(crate) mod duplicate;
pub(crate) mod director_annotations;
pub(crate) mod director_baseline;
pub(crate) mod director_review;
pub(crate) mod stress_audition;
pub(crate) mod ipa_annotations;
mod floor;
mod jobs;
mod live;
mod metrics;
mod package;
pub(crate) use package::recover_archive_imports;
#[cfg(test)]
pub(crate) use package::import_archive_fixture_with_hook;
mod preparation;
mod acting;
pub(crate) mod acting_api;
mod project;
mod read_along;
mod review_montage;
mod roles;
mod say;
mod take_fix;
mod text;
mod tracks;

pub(crate) use creation::from_transcript;
pub(crate) use jobs::{ref_limit, rename_voice, SpeechPaths};
pub(crate) use preparation::{dictionary_counts, prepare_text, unknown_words, PrepareError, PrepareText};

mod naming;
pub(crate) mod storage;
mod validation;
#[cfg(test)]
mod dictionary_lifecycle_tests;
pub(crate) use crate::platform::workspace::project_file as project_path;
pub(crate) use project::KIND;
pub(crate) use preparation::voice_tag;
pub(crate) use live::{playback_level, rms};
pub(crate) use say::is_echo;
pub(crate) use storage::{attach_dictionary, edit, load, load_with_revision, save, with_writer};
pub(crate) use validation::validate;

#[cfg(test)]
pub(crate) use floor::TEST_SLOT as FLOOR_SLOT;
#[cfg(test)]
mod drama_remarks_tests;
#[cfg(test)]
pub(crate) use live::{level_for_test, unduck_for_test};
#[cfg(test)]
pub(crate) use project::{from_text, SpeechProject};

pub(crate) use director::{ask_json, casting_rules, podcast_rules};

pub(crate) mod http {
    pub(crate) use super::api::archive_project_guard;
    pub(crate) use super::api::{
        ab, auto_cast, book_chapter, book_preview, cancel_book_import, check, create, delete, direct_speech, engines, export, export_check, export_file,
        export_reveal, export_save_as, exports_list, exports_to_folder, fix, fragment, from_book, from_subtitles, get, google_report, history,
        import_package, lint, list, media_file, media_peaks, music_studios, own_ref, package, put, quality, queue, queue_clear,
        queue_remove, renders, replace_text, restore, save_export, stress, synth, tags, take_file, take_peaks, timeline, tracks_import, tracks_music,
        tracks_upload, try_file, try_rule,
    };
    pub(crate) mod director {
        pub(crate) use super::super::director_api::{cast, enrich, extend, podcast};
    }
}

pub(crate) mod talk {
    pub(crate) use super::say::{
        guard_mic, listen_mute, listen_next, listen_start, listen_stop, listen_text, mic_state_route, start, state, stop, stop_all, text,
        voice_get, voice_set,
    };
    pub(crate) use super::floor::{say_continue, voice_floor};
    pub(crate) use super::metrics::{lines as listen_lines, metrics as listen_metrics};
    pub(crate) use super::bench::route as bench;
    pub(crate) use super::roles::{role_review, role_set, roles};
}

pub(crate) use roles::playing as role_playing;

pub use bench::live_bench;

pub(crate) mod floor_settings {
    pub(crate) use super::floor::{guard, is_value, turn, with_defaults, Guard, Turn};
}

pub(crate) mod stream {
    pub(crate) use super::live::{events, Mark, Phrase};
    #[cfg(test)]
    pub(crate) use super::live::said_aloud_for_test;
}

mod synthesis;
#[path = "performance/scene_persistence.rs"]
pub(crate) mod scene_persistence;
#[path = "performance/scene_director.rs"]
pub(crate) mod scene_director;
#[path = "performance/chapter_batch.rs"]
pub(crate) mod chapter_batch;
