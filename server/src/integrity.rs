//! Download integrity: SHA-256 pinning for externally fetched binaries and models.
//! Hashes are recorded at release time (CrispASR GitHub release asset digests,
//! Hugging Face LFS blob OIDs) and verified after download so a compromised
//! mirror (`ghfast.top`, `gh-proxy.com`, `hf-mirror.com`) cannot swap payloads.
use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use std::path::Path;

/// CrispASR v0.8.55 release asset digests, from the GitHub Release API
/// (`digest: sha256:…`) at v0.8.55 publish time (2026-11-21). Keyed by asset name.
pub const CRISPASR_V0_8_55_SHA256: &[(&str, &str)] = &[
    ("crispasr-windows-x86_64-vulkan.zip", "17c49ce37de0eedb8aa5077564fd29ec5f789c440057c3126cbe09bf7dd88c33"),
    ("crispasr-windows-x86_64-cuda13.zip", "55110590ae8d32a973ad04b7096884f3eb958e73aa6171ad14481c31c3549c92"),
    ("crispasr-windows-x86_64-cpu.zip", "f3b9643b7874e66cd366cda81d37d101677f18ab6e3a3255ff65dae19a439740"),
    ("crispasr-windows-x86_64-cpu-legacy.zip", "38da2792bb8afd36b7b0eea568bd33f36c42ee3d2736ff0334e06c36316d4527"),
    ("crispasr-macos-arm64.tar.gz", "859b22e9af4114633ddd8d6d02d6ed4c88288fa9fe908306d9c9c93deac00ef2"),
    ("crispasr-macos-x86_64.tar.gz", "a2378f2631cdb06f397dc9692d0556c217470950b839f24d9d519af8830e14a1"),
    ("crispasr-macos-x86_64-cpu-legacy.tar.gz", "fd25b6c2948217c469649268cfa649669d6e5954747ea3aeb907c0f9e6e2caa4"),
    ("crispasr-linux-arm64.tar.gz", "9d70561bb67d6ff2e6922ea4ebc871b1951e3ede353c44b78a34cd1e1f801697"),
    ("crispasr-linux-x86_64.tar.gz", "93fae68ebd8d22e705447ce01d4953003628ec6b42fddf446ea6892a9c6899ed"),
    ("crispasr-linux-x86_64-cpu-legacy.tar.gz", "2842be2d72131124b984ab2fbefaec0dca4c73f89b67bf5d55cd5e34d8a3d8e4"),
    ("crispasr-linux-x86_64-cuda13.tar.gz", "22f7d3107dccb36d08f9950ae37801e78d3845dd9ec8493accfcc727ec685092"),
    ("crispasr-linux-x86_64-vulkan.tar.gz", "383e09a387601016daf75024ccb9f891c55e4bb5c5c2c24d2549c0cb08726976"),
];

pub fn crispasr_expected_sha256(asset: &str) -> Option<&'static str> {
    CRISPASR_V0_8_55_SHA256.iter().find(|(n, _)| *n == asset).map(|(_, h)| *h)
}

/// Streams `path` through SHA-256 without loading the file into memory.
pub fn file_sha256(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verifies `path` matches `expected` (case-insensitive hex). Returns a clear
/// error naming the file and both digests so users can report the mismatch.
pub fn verify_sha256(path: &Path, expected: &str) -> Result<()> {
    let got = file_sha256(path)?;
    if got.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(anyhow!(
            "下载文件完整性校验失败（{}）：期望 SHA-256 {}，实际 {}。\
             文件已拒绝使用，可能被下载镜像篡改或传输损坏；请重试下载，\
             若反复失败请检查网络代理或镜像设置。",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("未知文件"),
            expected,
            got
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_digests_are_well_formed_and_cover_current_assets() {
        assert_eq!(CRISPASR_V0_8_55_SHA256.len(), 12);
        for (name, hash) in CRISPASR_V0_8_55_SHA256 {
            assert!(hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()), "{name}");
        }
        assert!(crispasr_expected_sha256("crispasr-windows-x86_64-cpu.zip").is_some());
        assert!(crispasr_expected_sha256("crispasr-macos-arm64.tar.gz").is_some());
        assert!(crispasr_expected_sha256("not-an-asset.zip").is_none());
    }

    #[test]
    fn verifies_file_digest_and_rejects_mismatch() {
        let dir = std::env::temp_dir().join(format!("pdesk-verify-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("sample.bin");
        std::fs::write(&f, b"podcast-desk").unwrap();
        let real = file_sha256(&f).unwrap();
        assert_eq!(real.len(), 64);
        assert!(verify_sha256(&f, &real).is_ok());
        assert!(verify_sha256(&f, &real.to_ascii_uppercase()).is_ok());
        let err = verify_sha256(&f, &"0".repeat(64)).unwrap_err().to_string();
        assert!(err.contains("完整性校验失败"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
