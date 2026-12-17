//! A checked package index. Media stays in its original ZIP until copied to
//! an owned destination; only format metadata and the existing capped
//! performance recording set need resident bytes.
use super::*;
use std::cell::RefCell;
use std::io::{self, Cursor, Seek};

const MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const PROJECT_BYTES: u64 = 64 * 1024 * 1024;
// This cap concerns only the nested reference library, not book media.
const NESTED_ZIP_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Member {
    index: usize,
    size: u64,
}

pub(super) struct CheckedZip<R> {
    zip: RefCell<zip::ZipArchive<R>>,
    members: BTreeMap<String, Member>,
}

impl<R: Read + Seek> CheckedZip<R> {
    pub(super) fn open(source: R) -> Result<Self, String> {
        let mut zip = zip::ZipArchive::new(source).map_err(|_| t!("speechproj-not-a-package"))?;
        let mut members = BTreeMap::new();
        let mut sample_budget = SAMPLE_BUDGET;
        for index in 0..zip.len() {
            let f = zip.by_index_raw(index).map_err(|e| e.to_string())?;
            if f.is_dir() {
                continue;
            }
            let name = f.name().map_err(|e| e.to_string())?.replace('\\', "/");
            if name.contains("..") || name.starts_with('/') {
                return Err(t!("speechproj-bad-path", path = name));
            }
            let size = f.size();
            if name == "voices.zip" && size > NESTED_ZIP_BYTES {
                return Err("speechproj: oversized voice archive".into());
            }
            if name.starts_with("performance/") {
                sample_budget = sample_budget
                    .checked_sub(size)
                    .ok_or("performance: archive too large")?;
            }
            if members.insert(name, Member { index, size }).is_some() {
                return Err("speechproj: duplicate entry".into());
            }
        }
        Ok(Self {
            zip: RefCell::new(zip),
            members,
        })
    }

    pub(super) fn size(&self, name: &str) -> Option<u64> {
        self.members.get(name).map(|member| member.size)
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &String> {
        self.members.keys()
    }

    pub(super) fn manifest(&self) -> Result<Manifest, String> {
        if self.size("manifest.json").is_none() {
            return Err(t!("speechproj-not-a-package"));
        }
        self.json("manifest.json", MANIFEST_BYTES)
    }

    pub(super) fn project(&self) -> Result<SpeechProject, String> {
        self.json("project.json", PROJECT_BYTES)
    }

    fn json<T: serde::de::DeserializeOwned>(&self, name: &str, max: u64) -> Result<T, String> {
        if self.size(name).is_some_and(|size| size > max) {
            return Err(format!("speechproj: oversized {name}"));
        }
        serde_json::from_slice(&self.bytes(name, max)?)
            .map_err(|e| t!("speechproj-bad-manifest", detail = e.to_string()))
    }

    pub(super) fn bytes(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        let size = self
            .size(name)
            .ok_or_else(|| t!("speechproj-asset-missing", path = name.to_string()))?;
        if size > max {
            return Err(format!("speechproj: oversized {name}"));
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size as usize)
            .map_err(|e| e.to_string())?;
        self.transfer(name, &mut bytes)?;
        Ok(bytes)
    }

    pub(super) fn verify(&self, asset: &Asset) -> Result<(), String> {
        let size = self.size(&asset.path)
            .ok_or_else(|| t!("speechproj-asset-missing", path = asset.path.clone()))?;
        if size != asset.size || self.transfer(&asset.path, io::sink())? != asset.sha256
        {
            return Err(t!("speechproj-asset-damaged", path = asset.path.clone()));
        }
        Ok(())
    }

    /// Validate size including one EOF read (which validates ZIP CRC). Hash as
    /// we copy to avoid ever retaining an oversized media member in memory.
    pub(super) fn transfer(&self, name: &str, mut output: impl Write) -> Result<String, String> {
        let member = self
            .members
            .get(name)
            .ok_or_else(|| t!("speechproj-asset-missing", path = name.to_string()))?;
        let mut zip = self.zip.borrow_mut();
        let mut f = zip.by_index(member.index).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut remaining = member.size;
        let mut chunk = [0; 64 * 1024];
        loop {
            let limit = (chunk.len() as u64).min(remaining.saturating_add(1)) as usize;
            let n = f.read(&mut chunk[..limit]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            remaining = remaining
                .checked_sub(n as u64)
                .ok_or("speechproj: inconsistent entry size")?;
            let data = &chunk[..n];
            hash.update(data);
            output.write_all(data).map_err(|e| e.to_string())?;
        }
        if remaining != 0 {
            return Err("speechproj: inconsistent entry size".into());
        }
        Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
}

pub(super) type SliceZip<'a> = CheckedZip<Cursor<&'a [u8]>>;

#[cfg(test)]
#[test]
fn media_copies_in_fixed_windows_even_above_json_budget() {
    let payload: Vec<u8> = (0..150_000).map(|n| (n % 251) as u8).collect();
    let file = "audio/fixture.flac";
    let pkg = super::super::package::boundary_tests::legacy_package(b"{}", &[(file, &payload)]);
    let archive = CheckedZip::open(Cursor::new(&pkg)).unwrap();
    assert!(archive.json::<serde_json::Value>("project.json", 1).unwrap_err().contains("oversized"));
    let mut total = 0;
    struct BoundedWriter<'a>(&'a mut usize, &'a [u8]);
    impl Write for BoundedWriter<'_> {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            assert!(data.len() <= 64 * 1024);
            assert_eq!(data, &self.1[*self.0..*self.0 + data.len()]);
            *self.0 += data.len();
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    assert_eq!(archive.transfer(file, BoundedWriter(&mut total, &payload)).unwrap(), sha(&payload));
    assert_eq!(total, payload.len());
    for (size, sha256) in [
        (payload.len() as u64 + 1, sha(&payload)),
        (payload.len() as u64, sha(b"bad digest")),
    ] {
        assert!(archive.verify(&Asset { path: file.into(), size, sha256 }).is_err());
    }
}
