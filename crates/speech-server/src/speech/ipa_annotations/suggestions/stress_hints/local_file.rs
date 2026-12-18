//! Open one optional dictionary without following Windows path redirections.
//! No unchecked path is passed to Win32 file/metadata APIs. This is deliberately
//! narrower than ordinary Studio model paths: other platforms and unverified
//! volumes retain the built-in lexical preview, not this optional file lookup.

#[cfg(not(windows))]
pub(super) fn open(_: &std::path::Path, _: &dyn Fn() -> bool) -> Option<std::fs::File> {
    None
}

#[cfg(windows)]
pub(super) fn open(path: &std::path::Path, current: &dyn Fn() -> bool) -> Option<std::fs::File> {
    windows::open_local(path, current)
}

#[cfg(windows)]
pub(in crate::speech::ipa_annotations) use windows::install::{Destination, Fault, Stage};

#[cfg(windows)]
mod windows {
    pub(super) mod install;
    use std::{
        fs::File,
        mem::size_of,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle},
        },
        path::Path,
        ptr::null_mut,
    };
    use windows_sys::{
        Wdk::{
            Foundation::OBJECT_ATTRIBUTES,
            Storage::FileSystem::{
                FileFsDeviceInformation, NtOpenFile, NtQueryVolumeInformationFile,
                FILE_OPEN_NO_RECALL, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
            },
        },
        Win32::{
            Foundation::{
                INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
                STATUS_INVALID_PARAMETER, STATUS_SUCCESS, UNICODE_STRING,
            },
            Storage::FileSystem::{
                FileAttributeTagInfo, GetFileInformationByHandleEx, QueryDosDeviceW,
                FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE,
                FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
                FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_DEVICE_DISK,
                FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ, FILE_TRAVERSE, SYNCHRONIZE,
            },
            System::IO::IO_STATUS_BLOCK,
        },
    };

    fn separator(c: u16) -> bool {
        c == b'\\' as u16 || c == b'/' as u16
    }

    fn reserved(name: &[u16]) -> bool {
        let stem = String::from_utf16_lossy(name);
        let stem = stem
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(*prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
    }

    fn segments(raw: &[u16]) -> Option<(u16, Vec<&[u16]>)> {
        let [drive, colon, slash, tail @ ..] = raw else {
            return None;
        };
        if !(b'A' as u16..=b'Z' as u16).contains(drive)
            && !(b'a' as u16..=b'z' as u16).contains(drive)
        {
            return None;
        }
        if *colon != b':' as u16 || !separator(*slash) || raw.len() > 32_000 {
            return None;
        }
        let components = tail.split(|&c| separator(c)).collect::<Vec<_>>();
        if components.iter().any(|part| {
            part.is_empty()
                || part.len() > 255
                || part
                    .last()
                    .is_some_and(|&c| c == b'.' as u16 || c == b' ' as u16)
                || part
                    .iter()
                    .any(|&c| c < 32 || [34, 42, 58, 60, 62, 63, 124].contains(&c))
                || reserved(part)
        }) {
            return None;
        }
        Some((*drive, components))
    }

    fn disk_device(name: &[u16]) -> bool {
        const PREFIX: &str = r"\Device\HarddiskVolume";
        let Some(digits) = name.get(PREFIX.len()..) else {
            return false;
        };
        name[..PREFIX.len()]
            .iter()
            .copied()
            .eq(PREFIX.encode_utf16())
            && !digits.is_empty()
            && digits
                .iter()
                .all(|n| (b'0' as u16..=b'9' as u16).contains(n))
    }

    fn physical_root(drive: u16) -> Option<Vec<u16>> {
        let dos = [drive, b':' as u16, 0];
        let mut mapping = [0u16; 256];
        // SAFETY: dos is a NUL-terminated single drive name; mapping is a
        // writable 256-WCHAR buffer. This queries the DOS device namespace,
        // not a file or drive, and addresses no network path.
        let size =
            unsafe { QueryDosDeviceW(dos.as_ptr(), mapping.as_mut_ptr(), mapping.len() as u32) };
        let returned = mapping.get(..size as usize)?;
        let first = returned.iter().position(|&c| c == 0)?;
        let name = &returned[..first];
        if !disk_device(name) {
            return None;
        }
        // Bind directly to this physical volume name. Do not reopen D:\ after
        // proof: a DOS drive alias can change without our knowledge.
        Some(name.iter().copied().chain([b'\\' as u16]).collect())
    }

    fn no_reparse_open(name: &[u16], parent: Option<&File>, directory: bool) -> Option<File> {
        open_plain(name, parent, directory).ok()
    }

    fn open_plain(name: &[u16], parent: Option<&File>, directory: bool) -> Result<File, i32> {
        let length = name
            .len()
            .checked_mul(2)
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(STATUS_INVALID_PARAMETER)?;
        let mut handle = null_mut();
        let mut io = IO_STATUS_BLOCK::default();
        let name = UNICODE_STRING {
            Length: length,
            MaximumLength: length,
            Buffer: name.as_ptr().cast_mut(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: parent.map_or(null_mut(), AsRawHandle::as_raw_handle),
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            ..Default::default()
        };
        // SAFETY: name/attributes and IO out-parameters live across this
        // synchronous NtOpenFile call; UNICODE_STRING is byte-counted and
        // read-only to the OS. The parent File stays open throughout. Its
        // object name is one validated component, never an absolute alias.
        // Do not combine DIRECTORY_FILE with OPEN_REPARSE_POINT: open
        // metadata-only for directories and verify exact type afterwards.
        let status = unsafe {
            NtOpenFile(
                &mut handle,
                FILE_READ_ATTRIBUTES
                    | SYNCHRONIZE
                    | if directory {
                        FILE_TRAVERSE
                    } else {
                        FILE_READ_DATA
                    },
                &attributes,
                &mut io,
                FILE_SHARE_READ,
                FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT | FILE_OPEN_NO_RECALL,
            )
        };
        if status < 0 {
            return Err(status);
        }
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(STATUS_INVALID_PARAMETER);
        }
        // SAFETY: NT success with a non-null valid handle transfers ownership
        // to this caller. File closes exactly once, also on any later refusal.
        let file = unsafe { File::from_raw_handle(handle) };
        if status != STATUS_SUCCESS || !plain_attributes(&file, directory) {
            return Err(STATUS_INVALID_PARAMETER);
        }
        Ok(file)
    }

    fn plain_attributes(file: &File, directory: bool) -> bool {
        let mut meta = FILE_ATTRIBUTE_TAG_INFO::default();
        let forbidden = FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
        // SAFETY: live synchronous file handle and a writable output of the
        // documented FileAttributeTagInfo structure size.
        let got = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileAttributeTagInfo,
                (&mut meta as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        };
        got != 0
            && meta.FileAttributes & forbidden == 0
            && (meta.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) == directory
    }

    #[repr(C)]
    struct DeviceInfo {
        kind: u32,
        characteristics: u32,
    }

    fn fixed_local(file: &File) -> bool {
        // FILE_FS_DEVICE_INFORMATION: two ULONGs. A failing or unfamiliar
        // query is not a local filesystem proof.
        const FILE_REMOTE_DEVICE: u32 = 0x10;
        const FILE_REMOVABLE_MEDIA: u32 = 0x01;
        let mut info = DeviceInfo {
            kind: 0,
            characteristics: 0,
        };
        let mut io = IO_STATUS_BLOCK::default();
        // SAFETY: file is open on the pinned volume and remains borrowed;
        // DeviceInfo exactly matches FILE_FS_DEVICE_INFORMATION's C layout.
        // Both writable buffers live through the synchronous volume query.
        let status = unsafe {
            NtQueryVolumeInformationFile(
                file.as_raw_handle(),
                &mut io,
                (&mut info as *mut DeviceInfo).cast(),
                size_of::<DeviceInfo>() as u32,
                FileFsDeviceInformation,
            )
        };
        status == STATUS_SUCCESS
            && io.Information == size_of::<DeviceInfo>()
            && info.kind == FILE_DEVICE_DISK
            && info.characteristics & (FILE_REMOTE_DEVICE | FILE_REMOVABLE_MEDIA) == 0
    }

    pub(super) fn open_local(path: &Path, current: &dyn Fn() -> bool) -> Option<File> {
        let source = path.as_os_str().encode_wide().collect::<Vec<_>>();
        let (drive, parts) = segments(&source)?;
        if !current() {
            return None;
        }
        let native = physical_root(drive)?;
        let root = no_reparse_open(&native, None, true)?;
        if !fixed_local(&root) {
            return None;
        }
        // Hold every checked directory (read sharing only). Even if another
        // directory pathname is swapped, the next single-component NT open
        // addresses the verified parent object, with reparsing disabled.
        let mut ancestors = vec![root];
        for (index, name) in parts.iter().enumerate() {
            if !current() {
                return None;
            }
            let directory = index + 1 < parts.len();
            let opened = no_reparse_open(name, ancestors.last(), directory)?;
            if directory {
                ancestors.push(opened);
            } else {
                return current().then_some(opened);
            }
        }
        None
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[test]
        fn only_absolute_local_disk_lexical_shapes_are_passed_to_the_os() {
            for text in [
                r"\\server\share\models\file",
                r"\\?\UNC\server\share\x",
                r"\\.\C:\path",
                r"\\?\C:\path",
                r"\??\C:\secret",
                r"C:relative",
                r"\relative",
                r"C:\x\..\y",
                r"C:\x\.\y",
                r"C:\x\y:stream",
                r"C:\x\y.",
                r"C:\x\NUL.txt",
                r"C:\x\COM¹",
                r"C:\x\\y",
                "C:\\x\\y\0",
            ] {
                let units: Vec<_> = text.encode_utf16().collect();
                assert!(segments(&units).is_none(), "{text}");
                assert!(open_local(Path::new(text), &|| panic!(
                    "bad path must never reach filesystem"
                ))
                .is_none());
            }
            assert!(segments(
                &r"C:/Models/Документы/file"
                    .encode_utf16()
                    .collect::<Vec<_>>()
            )
            .is_some());
            for target in [
                r"\??\C:\local\folder",
                r"\Device\Mup\server",
                r"\Device\LanmanRedirector",
                r"\Device\CdRom1",
                r"\Device\HarddiskVolume5\folder",
            ] {
                assert!(
                    !disk_device(&target.encode_utf16().collect::<Vec<_>>()),
                    "{target}"
                );
            }
            assert!(disk_device(
                &r"\Device\HarddiskVolume15"
                    .encode_utf16()
                    .collect::<Vec<_>>()
            ));
        }

        #[test]
        fn opens_local_leaf_but_not_junctions_or_a_renamed_held_parent() {
            use std::io::Read;
            let t = tempfile::tempdir().unwrap();
            let real = t.path().join("real");
            let junction = t.path().join("models");
            let child = real.join("child");
            let leaf = child.join("pack.ucd");
            fs::create_dir_all(&child).unwrap();
            fs::write(&leaf, b"local fixture").unwrap();
            let mut read = Vec::new();
            open_local(&leaf, &|| true)
                .expect("ordinary local pinned path")
                .read_to_end(&mut read)
                .unwrap();
            assert_eq!(read, b"local fixture");
            // A directory junction needs no symlink privilege. Its target is
            // also in this scratch fixture, so this test makes no remote access.
            crate::model_storage::test_make_junction(&real, &junction).unwrap();
            assert!(open_local(&junction.join("child").join("pack.ucd"), &|| true).is_none());
            assert!(open_local(&junction, &|| true).is_none());
            fs::remove_dir(&junction).unwrap(); // remove the junction itself, never its target
            assert!(leaf.is_file());

            let units = real.as_os_str().encode_wide().collect::<Vec<_>>();
            let (drive, parts) = segments(&units).unwrap();
            let mut anchor = no_reparse_open(&physical_root(drive).unwrap(), None, true).unwrap();
            for part in parts {
                anchor = no_reparse_open(part, Some(&anchor), true).unwrap();
            }
            assert!(fs::rename(&real, t.path().join("moved")).is_err()); // no DELETE sharing while anchored
            let held = no_reparse_open(
                &"child".encode_utf16().collect::<Vec<_>>(),
                Some(&anchor),
                true,
            )
            .unwrap();
            let read_only = no_reparse_open(
                &"pack.ucd".encode_utf16().collect::<Vec<_>>(),
                Some(&held),
                false,
            );
            assert!(read_only.is_some());
        }
    }
}
