//! Shared by build.rs and startup so the lower bound comes from the actual payload.
use std::{io, mem::size_of, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW, FILE_VER_GET_NEUTRAL,
    VFT_DLL, VS_FFI_SIGNATURE, VS_FIXEDFILEINFO,
};

pub type Version = [u16; 4];

fn invalid() -> io::Error {
    io::Error::other("invalid VC++ DLL version resource or original filename")
}

fn query<'a>(data: &'a mut [u8], key: &str, unit: usize) -> io::Result<&'a [u8]> {
    let key: Vec<_> = key.encode_utf16().chain([0]).collect();
    let mut value = ptr::null_mut();
    let mut len = 0;
    // VerQueryValueW returns a pointer into the version buffer. String lengths
    // are in UTF-16 code units, while fixed info and translations use bytes.
    let ok =
        unsafe { VerQueryValueW(data.as_mut_ptr().cast(), key.as_ptr(), &mut value, &mut len) };
    if ok == 0 || value.is_null() {
        return Err(invalid());
    }
    let start = (value as usize)
        .checked_sub(data.as_ptr() as usize)
        .ok_or_else(invalid)?;
    let bytes = (len as usize).checked_mul(unit).ok_or_else(invalid)?;
    data.get(start..)
        .and_then(|s| s.get(..bytes))
        .ok_or_else(invalid)
}

pub fn dll_version(path: &Path, name: &str) -> io::Result<Version> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Read the neutral resource from the DLL itself, never a localized sidecar.
    let flags = FILE_VER_GET_NEUTRAL;
    let size = unsafe { GetFileVersionInfoSizeExW(flags, wide.as_ptr(), ptr::null_mut()) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut buf = vec![0u32; (size as usize).div_ceil(4)];
    // The buffer is DWORD-aligned and holds at least size bytes.
    if unsafe { GetFileVersionInfoExW(flags, wide.as_ptr(), 0, size, buf.as_mut_ptr().cast()) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let data =
        unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), size as usize) };
    let fixed = query(data, r"\", 1)?;
    if fixed.len() < size_of::<VS_FIXEDFILEINFO>() {
        return Err(invalid());
    }
    // The fixed resource is a C struct of integer fields.
    let info = unsafe { fixed.as_ptr().cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    if info.dwSignature != VS_FFI_SIGNATURE as u32 || info.dwFileType != VFT_DLL as u32 {
        return Err(invalid());
    }
    let translation = query(data, r"\VarFileInfo\Translation", 1)?;
    let [a, b, c, d, ..] = *translation else {
        return Err(invalid());
    };
    let lang = u16::from_le_bytes([a, b]);
    let page = u16::from_le_bytes([c, d]);
    let key = format!(r"\StringFileInfo\{lang:04x}{page:04x}\OriginalFilename");
    let original = query(data, &key, 2)?;
    let units: Vec<_> = original
        .chunks_exact(2)
        .map(|x| u16::from_le_bytes([x[0], x[1]]))
        .collect();
    let original = String::from_utf16(&units).map_err(|_| invalid())?;
    if !original.trim_end_matches('\0').eq_ignore_ascii_case(name) {
        return Err(invalid());
    }
    Ok([
        (info.dwFileVersionMS >> 16) as u16,
        info.dwFileVersionMS as u16,
        (info.dwFileVersionLS >> 16) as u16,
        info.dwFileVersionLS as u16,
    ])
}
