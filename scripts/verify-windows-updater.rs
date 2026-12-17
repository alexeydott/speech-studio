//! Verify a Tauri Windows updater installer against the fork's configured public key.
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::{
    env,
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

fn decode_base64(value: &str) -> Result<String> {
    Ok(String::from_utf8(STANDARD.decode(value.trim())?)?)
}

fn verify(installer: &Path, signature_file: &Path) -> Result<()> {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../desktop/src-tauri/tauri.windows.conf.json"))?;
    let encoded = config["plugins"]["updater"]["pubkey"]
        .as_str()
        .context("missing Windows updater public key")?;
    let key = PublicKey::decode(&decode_base64(encoded)?)?;
    let mut encoded_signature = String::new();
    File::open(signature_file)?
        .take(16_385)
        .read_to_string(&mut encoded_signature)?;
    if encoded_signature.len() > 16_384 {
        bail!("oversized updater signature");
    }
    let signature = Signature::decode(&decode_base64(&encoded_signature)?)?;
    let mut verifier = key.verify_stream(&signature)?;
    let mut installer = BufReader::new(File::open(installer)?);
    let mut chunk = [0; 64 * 1024];
    loop {
        let n = installer.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        verifier.update(&chunk[..n]);
    }
    verifier
        .finalize()
        .context("verify Windows updater signature")
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [installer, signature] = args.as_slice() else {
        bail!("Usage: verify-windows-updater <installer.exe> <installer.exe.sig>");
    };
    verify(Path::new(installer), Path::new(signature))?;
    println!("[OK] installer signature matches the configured Windows updater public key");
    Ok(())
}
