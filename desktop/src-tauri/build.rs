use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
#[path = "src/standalone/version.rs"]
mod version;

const CRT: &[(&str, bool)] = &[
    ("MSVCP140.dll", false),
    ("MSVCP140_1.dll", false),
    ("MSVCP140_ATOMIC_WAIT.dll", false),
    ("VCOMP140.DLL", true),
    ("VCRUNTIME140.dll", false),
    ("VCRUNTIME140_1.dll", false),
];

fn payload() {
    println!("cargo:rustc-check-cfg=cfg(standalone_crt)");
    println!("cargo:rerun-if-changed=src/standalone/version.rs");
    for name in [
        "SPEECH_STUDIO_STANDALONE_CRT",
        "SPEECH_STUDIO_STANDALONE_OPENMP",
        "SPEECH_STUDIO_REQUIRE_STANDALONE",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut code = "static EMBEDDED_CRT: &[(&str, &[u8])] = &[\n".to_owned();
    let crt = env::var_os("SPEECH_STUDIO_STANDALONE_CRT").map(PathBuf::from);
    let omp = env::var_os("SPEECH_STUDIO_STANDALONE_OPENMP").map(PathBuf::from);
    let required = env::var("SPEECH_STUDIO_REQUIRE_STANDALONE").as_deref() == Ok("1");
    #[cfg(windows)]
    let mut version = None;
    #[cfg(not(windows))]
    let version: Option<[u16; 4]> = None;
    match (crt, omp) {
        (Some(crt), Some(omp)) => {
            println!("cargo:rustc-cfg=standalone_crt");
            assert_eq!(env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("windows"));
            assert_eq!(env::var("CARGO_CFG_TARGET_ARCH").as_deref(), Ok("x86_64"));
            for &(name, openmp) in CRT {
                let file = locate(if openmp { &omp } else { &crt }, name);
                #[cfg(windows)]
                {
                    let current = version::dll_version(&file, name)
                        .unwrap_or_else(|e| panic!("Invalid Redistributable {name}: {e}"));
                    assert_eq!(current[0], 14, "Expected VC++ 14: {name}");
                    assert_eq!(*version.get_or_insert(current), current, "Mixed VC++ versions: {name}");
                }
                println!("cargo:rerun-if-changed={}", file.display());
                code.push_str(&format!("({name:?}, include_bytes!({file:?})),\n"));
            }
        }
        (None, None) if !required => {}
        _ => panic!("Standalone payload missing. Run scripts/build-windows.ps1 -Standalone with official x64 VS Redist installed."),
    }
    code.push_str("];\n");
    code.push_str(&format!(
        "const EMBEDDED_CRT_VERSION: Option<[u16; 4]> = {version:?};\n"
    ));
    fs::write(output.join("standalone_payload.rs"), code)
        .expect("write standalone payload manifest");
}

fn locate(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    let data = fs::read(&path).unwrap_or_else(|e| panic!("Redistributable {name} missing: {e}"));
    assert!(
        data.len() > 64 && data.len() < 4 * 1024 * 1024 && data.starts_with(b"MZ"),
        "Invalid Redistributable {name}"
    );
    let pe = u32::from_le_bytes(data[0x3c..0x40].try_into().unwrap()) as usize;
    assert!(
        data.get(pe..)
            .is_some_and(|h| h.starts_with(b"PE\0\0\x64\x86")),
        "Redistributable {name} is not x64"
    );
    path
}

fn main() {
    payload();
    tauri_build::build();
}
