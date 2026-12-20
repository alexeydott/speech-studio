use super::{
    fail, reparse,
    version::{dll_version, Version},
    CRT_NAMES,
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek},
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    Security::{
        Cryptography::{
            szOID_ORGANIZATION_NAME, CertGetNameStringW, CertVerifyCertificateChainPolicy,
            CERT_CHAIN_POLICY_MICROSOFT_ROOT, CERT_CHAIN_POLICY_PARA, CERT_CHAIN_POLICY_STATUS,
            CERT_NAME_ATTR_TYPE, MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG,
        },
        WinTrust::*,
    },
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
};

// The provider owns the signer and certificate until WTD_STATEACTION_CLOSE.
unsafe fn microsoft_publisher(state: HANDLE) -> io::Result<()> {
    if state.is_null() {
        return Err(fail("missing Authenticode state"));
    }
    let provider = WTHelperProvDataFromStateData(state);
    if provider.is_null() {
        return Err(fail("missing Authenticode provider"));
    }
    let Some(signer) = WTHelperGetProvSignerFromChain(provider, 0, 0, 0).as_ref() else {
        return Err(fail("missing Authenticode signer"));
    };
    if signer.dwError != 0 || signer.pChainContext.is_null() || signer.csCertChain == 0 {
        return Err(io::Error::other(format!(
            "invalid signer chain ({:#010x})",
            signer.dwError
        )));
    }
    let Some(leaf) = signer.pasCertChain.as_ref() else {
        return Err(fail("missing signing certificate chain"));
    };
    if leaf.pCert.is_null() {
        return Err(fail("missing signing certificate"));
    }
    let params = CERT_CHAIN_POLICY_PARA {
        cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
        // VC redistributables chain to the Microsoft application root.
        dwFlags: MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG,
        ..Default::default()
    };
    let mut status = CERT_CHAIN_POLICY_STATUS {
        cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
        ..Default::default()
    };
    if CertVerifyCertificateChainPolicy(
        CERT_CHAIN_POLICY_MICROSOFT_ROOT,
        signer.pChainContext,
        &params,
        &mut status,
    ) == 0
    {
        return Err(io::Error::last_os_error());
    }
    if status.dwError != 0 {
        return Err(io::Error::other(format!(
            "untrusted Microsoft root ({:#010x})",
            status.dwError
        )));
    }
    let mut org = [0u16; 128];
    let count = CertGetNameStringW(
        leaf.pCert,
        CERT_NAME_ATTR_TYPE,
        0,
        szOID_ORGANIZATION_NAME.cast(),
        org.as_mut_ptr(),
        org.len() as u32,
    ) as usize;
    if count <= 1
        || count > org.len()
        || !org[..count - 1]
            .iter()
            .copied()
            .eq("Microsoft Corporation".encode_utf16())
    {
        return Err(fail("unexpected publisher for VC++ DLL"));
    }
    Ok(())
}

fn verify_signature(path: &Path, file: &File) -> io::Result<()> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: file.as_raw_handle(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // Keep the UTF-16 path, borrowed handle and both request structs alive
    // through CLOSE, including when Windows rejects the signature.
    let (verified, closed) = unsafe {
        let result = WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            std::ptr::from_mut(&mut data).cast(),
        );
        let verified = if result == 0 {
            microsoft_publisher(data.hWVTStateData)
        } else {
            Err(io::Error::other(format!(
                "Authenticode verification failed ({result:#010x})"
            )))
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let closed = WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            std::ptr::from_mut(&mut data).cast(),
        );
        (verified, closed)
    };
    verified?;
    if closed != 0 {
        return Err(io::Error::other(format!(
            "WinVerifyTrust close failed ({closed:#010x})"
        )));
    }
    Ok(())
}

fn x64_dll(bytes: &[u8]) -> bool {
    if bytes.len() < 64 || !bytes.starts_with(b"MZ") {
        return false;
    }
    let offset = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
    let Some(header) = bytes.get(offset..).and_then(|b| b.get(..26)) else {
        return false;
    };
    header.starts_with(b"PE\0\0\x64\x86")
        && u16::from_le_bytes([header[22], header[23]]) & 0x2000 != 0 // IMAGE_FILE_DLL
        && header[24..26] == [0x0b, 0x02] // PE32+
}

fn inspect(path: &Path, name: &str) -> io::Result<(File, Version)> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || reparse(&meta) || !(65..4 * 1024 * 1024).contains(&meta.len()) {
        return Err(fail("invalid VC++ DLL file"));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut bytes)?;
    if !x64_dll(&bytes) {
        return Err(fail("expected an x64 DLL"));
    }
    file.rewind()?;
    verify_signature(path, &file)?;
    let version = dll_version(path, name)?;
    Ok((file, version))
}

pub(super) fn verify(dir: &Path, embedded: Version) -> io::Result<()> {
    // Deny write/delete sharing until the entire set has been validated.
    let mut handles = Vec::with_capacity(CRT_NAMES.len());
    let mut first = None;
    for name in CRT_NAMES {
        let (handle, version) =
            inspect(&dir.join(name), name).map_err(|e| io::Error::other(format!("{name}: {e}")))?;
        if embedded[0] != 14 || version[0] != 14 || version <= embedded {
            let [a, b, c, d] = version;
            let [w, x, y, z] = embedded;
            return Err(io::Error::other(format!(
                "{name} {a}.{b}.{c}.{d} differs from the embedded {w}.{x}.{y}.{z} and is not a newer VC++ 14 DLL"
            )));
        }
        if *first.get_or_insert(version) != version {
            return Err(io::Error::other(format!(
                "mixed VC++ DLL versions at {name}"
            )));
        }
        handles.push(handle);
    }
    Ok(())
}
