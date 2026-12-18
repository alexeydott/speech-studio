//! Secure, same-directory publication for a manually requested dictionary.
//! The existing local-volume/no-reparse reader is also the installer boundary.

use super::*;
use std::{mem::offset_of, ptr::null};
use windows_sys::{
    Wdk::Storage::FileSystem::{
        FileDispositionInformation, FileRenameInformation, NtCreateFile, NtSetInformationFile,
        FILE_CREATE, FILE_DIRECTORY_FILE, FILE_DISPOSITION_INFORMATION, FILE_NON_DIRECTORY_FILE,
        FILE_RENAME_INFORMATION,
    },
    Win32::{
        Foundation::{
            HANDLE, STATUS_NO_SUCH_FILE, STATUS_OBJECT_NAME_COLLISION,
            STATUS_OBJECT_NAME_NOT_FOUND, STATUS_OBJECT_PATH_NOT_FOUND,
        },
        Storage::FileSystem::{DELETE, FILE_ATTRIBUTE_NORMAL, FILE_WRITE_DATA},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::speech::ipa_annotations) enum Fault {
    Missing,
    Unsafe,
    Conflict,
    Io,
    Cleanup,
}

fn missing(status: i32) -> bool {
    matches!(
        status,
        STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND | STATUS_NO_SUCH_FILE
    )
}

pub(in crate::speech::ipa_annotations) struct Destination {
    // Keep the checked identity of every ancestor until publication and
    // cleanup end. Directory rename/delete sharing isn't permitted.
    directories: Vec<File>,
    name: Vec<u16>,
}

impl Destination {
    pub(in crate::speech::ipa_annotations) fn open(
        path: &Path,
        make_missing: bool,
        creatable_directories: usize,
    ) -> Result<Self, Fault> {
        let raw: Vec<_> = path.as_os_str().encode_wide().collect();
        let (drive, names) = segments(&raw).ok_or(Fault::Unsafe)?;
        let (&file, parents) = names.split_last().ok_or(Fault::Unsafe)?;
        if file.len() > 64
            || parents.len() < creatable_directories
            || !(2..=3).contains(&creatable_directories)
        {
            return Err(Fault::Unsafe);
        }
        let native = physical_root(drive).ok_or(Fault::Unsafe)?;
        let root = no_reparse_open(&native, None, true).ok_or(Fault::Unsafe)?;
        if !fixed_local(&root) {
            return Err(Fault::Unsafe);
        }
        let mut dirs = vec![root];
        for (at, part) in parents.iter().enumerate() {
            let parent = dirs.last().ok_or(Fault::Unsafe)?;
            let next = match open_plain(part, Some(parent), true) {
                Ok(dir) => dir,
                // Only the selected models directory and the catalogued
                // provider subdirectories may be created. Missing ancestors
                // above that scope require a prepared local models directory.
                Err(status) if missing(status) && at + creatable_directories >= parents.len() => {
                    if !make_missing {
                        return Err(Fault::Missing);
                    }
                    match create(part, parent, true) {
                        Ok(new) => new,
                        // Another instance may have created it first. Never
                        // trust that instance: reopen without following links.
                        Err(Fault::Conflict) => {
                            open_plain(part, Some(parent), true).map_err(|_| Fault::Unsafe)?
                        }
                        Err(problem) => return Err(problem),
                    }
                }
                Err(_) => return Err(Fault::Unsafe),
            };
            dirs.push(next);
        }
        Ok(Self {
            directories: dirs,
            name: file.to_owned(),
        })
    }

    fn directory(&self) -> &File {
        self.directories
            .last()
            .expect("destination has a held parent")
    }

    pub(in crate::speech::ipa_annotations) fn existing(&self) -> Result<Option<File>, Fault> {
        match open_plain(&self.name, Some(self.directory()), false) {
            Ok(file) => Ok(Some(file)),
            Err(status) if missing(status) => Ok(None),
            Err(_) => Err(Fault::Unsafe),
        }
    }

    pub(in crate::speech::ipa_annotations) fn stage(&self) -> Result<Stage<'_>, Fault> {
        let name: Vec<_> = format!(".ipa-dictionary-{}.tmp", uuid::Uuid::new_v4().simple())
            .encode_utf16()
            .collect();
        Ok(Stage {
            file: create(&name, self.directory(), false)?,
            destination: self,
            settled: false,
        })
    }
}

/// Only called with one clean child name of an already pinned directory.
/// FILE_CREATE refuses collisions instead of inspecting or following them.
fn create(name: &[u16], parent: &File, directory: bool) -> Result<File, Fault> {
    let length = name
        .len()
        .checked_mul(2)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or(Fault::Unsafe)?;
    let mut handle = null_mut();
    let mut io = IO_STATUS_BLOCK::default();
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: name.as_ptr().cast_mut(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let kind = if directory {
        FILE_DIRECTORY_FILE
    } else {
        FILE_NON_DIRECTORY_FILE
    };
    let access = if directory {
        FILE_TRAVERSE
    } else {
        FILE_WRITE_DATA | DELETE
    };
    // SAFETY: the borrowed parent is held, the basename is single-component
    // (checked original or our nonce), and all in/out buffers live through
    // this synchronous call. Only an unopened object may be created.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_READ_ATTRIBUTES | SYNCHRONIZE | access,
            &attributes,
            &mut io,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            if directory { FILE_SHARE_READ } else { 0 },
            FILE_CREATE,
            kind | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status < 0 {
        return Err(if status == STATUS_OBJECT_NAME_COLLISION {
            Fault::Conflict
        } else {
            Fault::Unsafe
        });
    }
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(Fault::Io);
    }
    // SAFETY: NT success transfers the newly opened handle to the caller.
    let file = unsafe { File::from_raw_handle(handle) };
    if status != STATUS_SUCCESS || !plain_attributes(&file, directory) {
        if !directory {
            // We own the exact FILE_CREATE handle, even if validation
            // rejected its attributes. Do not claim a clean stop if
            // marking it for deletion failed.
            delete_held(&file).map_err(|_| Fault::Cleanup)?;
        }
        return Err(Fault::Unsafe);
    }
    Ok(file)
}

pub(in crate::speech::ipa_annotations) struct Stage<'a> {
    file: File,
    destination: &'a Destination,
    settled: bool,
}

impl Stage<'_> {
    pub(in crate::speech::ipa_annotations) fn file(&mut self) -> &mut File {
        &mut self.file
    }

    pub(in crate::speech::ipa_annotations) fn publish(&mut self) -> Result<(), Fault> {
        // FILE_RENAME_INFORMATION has a trailing WCHAR array. Validate ABI
        // offsets with the SDK binding; no pointers into movable buffers.
        #[repr(C)]
        struct Rename {
            replace: u32,
            parent: HANDLE,
            length: u32,
            name: [u16; 64],
        }
        const _: () = {
            assert!(
                offset_of!(Rename, parent) == offset_of!(FILE_RENAME_INFORMATION, RootDirectory)
            );
            assert!(
                offset_of!(Rename, length) == offset_of!(FILE_RENAME_INFORMATION, FileNameLength)
            );
            assert!(offset_of!(Rename, name) == offset_of!(FILE_RENAME_INFORMATION, FileName));
        };
        let target = &self.destination.name;
        let mut request = Rename {
            replace: 0,
            parent: null_mut(),
            length: (target.len() * 2) as u32,
            name: [0; 64],
        };
        request.name[..target.len()].copy_from_slice(target);
        let mut io = IO_STATUS_BLOCK::default();
        // SAFETY: kernel receives the SDK layout and a validated single
        // name. Per FILE_RENAME_INFORMATION, a basename and NULL
        // RootDirectory keep the opened file in its current directory.
        // That directory and its ancestors remain pinned by Destination.
        // No-clobber rename is atomic; never reopen a path to publish.
        let result = unsafe {
            NtSetInformationFile(
                self.file.as_raw_handle(),
                &mut io,
                (&request as *const Rename).cast(),
                size_of::<Rename>() as u32,
                FileRenameInformation,
            )
        };
        if result == STATUS_SUCCESS {
            self.settled = true;
            Ok(())
        } else if result == STATUS_OBJECT_NAME_COLLISION {
            Err(Fault::Conflict)
        } else {
            Err(Fault::Io)
        }
    }

    /// Request deletion of exactly this exclusively held stage. Dropping
    /// the only handle completes deletion before the worker releases its job.
    pub(in crate::speech::ipa_annotations) fn discard(mut self) -> Result<(), Fault> {
        delete_held(&self.file)?;
        self.settled = true;
        Ok(())
    }
}

fn delete_held(file: &File) -> Result<(), Fault> {
    let mut io = IO_STATUS_BLOCK::default();
    let remove = FILE_DISPOSITION_INFORMATION { DeleteFile: true };
    // SAFETY: the exact unpublished stage was created with DELETE; never
    // reopen a name or delete a file someone substituted after this open.
    // The caller closes this handle without any further I/O after disposition.
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io,
            (&remove as *const FILE_DISPOSITION_INFORMATION).cast(),
            size_of::<FILE_DISPOSITION_INFORMATION>() as u32,
            FileDispositionInformation,
        )
    };
    if status == STATUS_SUCCESS {
        Ok(())
    } else {
        Err(Fault::Io)
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if !self.settled {
            let _ = delete_held(&self.file);
        }
    }
}
