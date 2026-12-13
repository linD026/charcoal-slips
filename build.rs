//! Build-time provisioning of the PDFium shared library.
//!
//! Fetches and SHA-256-verifies the `chromium/7881` PDFium release matching
//! `pdfium-render =0.9.3` (or copies from `PDFIUM_LIB_DIR` for offline builds)
//! into `OUT_DIR/libpdfium_embedded` so the compiled binary embeds PDFium and
//! runs standalone without external runtime libraries or network access.

use sha2::Digest as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TAG: &str = "chromium/7881";
const DOWNLOAD_ATTEMPTS: u32 = 4;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const RETRY_DELAY: Duration = Duration::from_secs(3);
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

struct Asset {
    name: &'static str,
    sha256: &'static str,
    member: &'static str,
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=PDFIUM_LIB_DIR");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is not set"));
    let output = out_dir.join("libpdfium_embedded");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    // Offline/custom override: embed a user-supplied library instead of fetching.
    if let Some(lib_dir) = std::env::var_os("PDFIUM_LIB_DIR") {
        let library = Path::new(&lib_dir).join(library_file_name(&target_os));
        println!("cargo::rerun-if-changed={}", library.display());
        fs::copy(&library, &output).unwrap_or_else(|e| {
            panic!(
                "Failed to copy {} from PDFIUM_LIB_DIR: {}",
                library.display(),
                e
            )
        });
        return;
    }

    // Reuse cached library in OUT_DIR across rebuilds.
    if output.exists() && fs::metadata(&output).map(|m| m.len() > 0).unwrap_or(false) {
        return;
    }

    let asset = asset(&target_os, &target_arch, &target_env).unwrap_or_else(|| {
        panic!(
            "No prebuilt PDFium binary for {target_arch}-{target_os}-{target_env}; set PDFIUM_LIB_DIR"
        )
    });

    let url = format!(
        "https://github.com/bblanchon/pdfium-binaries/releases/download/{}/{}",
        TAG.replace('/', "%2F"),
        asset.name
    );

    let archive =
        download(&url).unwrap_or_else(|e| panic!("Failed to download PDFium from {url}: {e}"));

    let digest = format!("{:x}", sha2::Sha256::digest(&archive));
    assert_eq!(
        digest, asset.sha256,
        "{} SHA-256 mismatch: expected {}, got {}",
        asset.name, asset.sha256, digest
    );

    let library = extract(&archive, asset.member).unwrap_or_else(|e| {
        panic!(
            "Failed to extract {} from {}: {e}",
            asset.member, asset.name
        )
    });

    fs::write(&output, library).expect("Failed to write embedded PDFium library to OUT_DIR");
}

/// Maps Cargo target triples to the matching `bblanchon/pdfium-binaries` archive and SHA-256.
fn asset(target_os: &str, target_arch: &str, target_env: &str) -> Option<Asset> {
    let (name, sha256) = match (target_os, target_arch, target_env) {
        ("linux", "x86_64", "gnu") => (
            "pdfium-linux-x64.tgz",
            "1470e21b8b4a3b4ad7f85684e2da11d94f3b69a86d81dee11b9b6709d927ac1d",
        ),
        ("linux", "aarch64", "gnu") => (
            "pdfium-linux-arm64.tgz",
            "ee7f7b7d5468958336a818c1cd580bdd20972846b7377b13f9a923d92d1d4674",
        ),
        ("linux", "x86_64", "musl") => (
            "pdfium-linux-musl-x64.tgz",
            "8a8cdfc6c79865269f74bf0e9ca476cdd8a9908ea7e0b0abcfc1525d59fb7257",
        ),
        ("linux", "aarch64", "musl") => (
            "pdfium-linux-musl-arm64.tgz",
            "4c6e678e820c390c3ffc1f720a25386e3b637aa42ecf99446672146d793dac46",
        ),
        ("macos", "x86_64", _) => (
            "pdfium-mac-x64.tgz",
            "6dedf83990e0e3d6b7c93c9e7589c5a126b0ae14b7464d76120cff7a26afb18b",
        ),
        ("macos", "aarch64", _) => (
            "pdfium-mac-arm64.tgz",
            "52e94ca5aa8847934330daf3f8150c190682c5ca93831468794f8b90d4392e40",
        ),
        ("windows", "x86_64", _) => (
            "pdfium-win-x64.tgz",
            "73cc0de638ac2095e7445bf56a38200a5b7c7ca0e9f4ba144598f2457377ac08",
        ),
        ("windows", "aarch64", _) => (
            "pdfium-win-arm64.tgz",
            "d3035d4d2cacac6ecd1a2ece197a3d702a1b2a58466276b9f870b8cb278a9d84",
        ),
        _ => return None,
    };
    // Windows archives keep the DLL in `bin/`; `lib/` holds the import library.
    let member = match target_os {
        "windows" => "bin/pdfium.dll",
        "macos" => "lib/libpdfium.dylib",
        _ => "lib/libpdfium.so",
    };
    Some(Asset {
        name,
        sha256,
        member,
    })
}

fn library_file_name(target_os: &str) -> &'static str {
    match target_os {
        "windows" => "pdfium.dll",
        "macos" => "libpdfium.dylib",
        _ => "libpdfium.so",
    }
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .into();

    let mut attempt = 1;
    loop {
        let result = agent.get(url).call().and_then(|mut response| {
            response
                .body_mut()
                .with_config()
                .limit(MAX_ARCHIVE_BYTES)
                .read_to_vec()
        });
        match result {
            Ok(archive) => return Ok(archive),
            Err(err) if attempt < DOWNLOAD_ATTEMPTS => {
                println!("cargo::warning=download of {url} failed ({err}), retrying");
                std::thread::sleep(RETRY_DELAY);
                attempt += 1;
            }
            Err(err) => return Err(err.to_string()),
        }
    }
}

fn extract(archive: &[u8], member: &str) -> Result<Vec<u8>, String> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let entries = tar.entries().map_err(|e| e.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?;
        if path == Path::new(member) {
            let mut library = Vec::new();
            entry.read_to_end(&mut library).map_err(|e| e.to_string())?;
            return Ok(library);
        }
    }
    Err(format!("archive missing {member}"))
}
