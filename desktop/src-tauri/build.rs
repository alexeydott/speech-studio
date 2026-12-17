use std::{
    env, fs,
    path::{Path, PathBuf},
};

const CRT: &[(&str, bool)] = &[
    ("MSVCP140.dll", false),
    ("MSVCP140_1.dll", false),
    ("MSVCP140_ATOMIC_WAIT.dll", false),
    ("VCOMP140.DLL", true),
    ("VCRUNTIME140.dll", false),
    ("VCRUNTIME140_1.dll", false),
];

fn payload() {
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
    match (crt,omp) {
        (Some(crt),Some(omp))=>{
            assert_eq!(env::var("CARGO_CFG_TARGET_OS").as_deref(),Ok("windows"));
            assert_eq!(env::var("CARGO_CFG_TARGET_ARCH").as_deref(),Ok("x86_64"));
            fn locate(folder:&Path,name:&str)->PathBuf{
                let path=folder.join(name);
                let data=fs::read(&path).unwrap_or_else(|e|panic!("Redistributable {name} missing: {e}"));
                assert!(data.len()>64 && data.len()<4*1024*1024 && &data[..2]==b"MZ","Invalid Redistributable {name}");
                let pe=u32::from_le_bytes(data[0x3c..0x40].try_into().unwrap()) as usize;
                assert!(data.get(pe..pe+6)==Some(b"PE\0\0\x64\x86".as_slice()),"Redistributable {name} is not x64");
                path
            }
            for &(name,openmp) in CRT{
                let file=locate(if openmp{&omp}else{&crt},name);
                println!("cargo:rerun-if-changed={}",file.display());
                code.push_str(&format!("({name:?}, include_bytes!({file:?})),\n"));
            }
        }
        (None,None) if !required=>{},
        _=>panic!("Standalone payload missing. Run scripts/build-windows.ps1 -Standalone with official x64 VS Redist installed."),
    }
    code.push_str("];\n");
    fs::write(output.join("standalone_payload.rs"), code)
        .expect("write standalone payload manifest");
}

fn main() {
    payload();
    tauri_build::build();
}
