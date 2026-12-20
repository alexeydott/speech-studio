pub(crate) use speech_text::fs::write_atomic;

use std::{io, path::Path};

/// Consume a private stage or backup without replacing a competing destination.
pub(crate) fn move_new(source: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let (from, to) = (wide(source), wide(dest));
        // No REPLACE_EXISTING or COPY_ALLOWED. A same-volume move preserves rollback identity.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::hard_link(source, dest)?;
        // Once linked, the caller must track the published file even if the stage remains.
        if let Err(e) = std::fs::remove_file(source) {
            tracing::warn!("could not retire private stage {}: {e}", source.display());
        }
    }
    Ok(())
}
