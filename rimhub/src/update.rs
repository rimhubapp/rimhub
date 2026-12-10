//! GitHub's release manifest and cargo-packager's minisign installer signatures.

use crate::language::tr;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use cargo_packager_updater::{RemoteRelease, UpdateFormat};
use minisign_verify::{PublicKey, Signature};
use semver::Version;

const RELEASES: &str = "https://github.com/rimhubapp/rimhub/releases";
const RELEASE_LIST: &str = "https://api.github.com/repos/rimhubapp/rimhub/releases?per_page=20";
pub const MANIFEST_URL: &str =
    "https://github.com/rimhubapp/rimhub/releases/latest/download/latest.json";
const PUBLIC_KEY: &str = include_str!("../keys/updater.pub");
const TARGET: &str = "windows-x86_64";
const MANIFEST_LIMIT: u64 = 256 * 1024;
const INSTALLER_LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Clone)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    signature: String,
}

impl Release {
    fn installer_name(&self) -> String {
        format!("rimhub_{}_x64-setup.exe", self.version)
    }

    fn installer_url(&self) -> String {
        format!(
            "{RELEASES}/download/v{}/{}",
            self.version,
            self.installer_name()
        )
    }

    pub fn demo() -> Self {
        Self {
            version: Version::new(current_version().major + 1, 0, 0),
            notes: "Saved lists open faster.\nSettings now follow your system's text size.".into(),
            signature: String::new(),
        }
    }
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package version is valid semver")
}

/// Newer than this build; a pre-release only when `beta` ones are wanted.
pub fn should_offer(version: &Version, beta: bool) -> bool {
    (beta || version.pre.is_empty()) && version.cmp_precedence(&current_version()).is_gt()
}

/// The tag of the newest published release with an update manifest, pre-releases included, in
/// GitHub's list of releases.
fn newest_tag(json: &[u8]) -> Option<String> {
    let releases: serde_json::Value = serde_json::from_slice(json).ok()?;
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true)
        .filter(|r| {
            r["assets"]
                .as_array()
                .is_some_and(|assets| assets.iter().any(|a| a["name"] == "latest.json"))
        })
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag.strip_prefix('v')?).ok()?;
            Some((version, tag.to_owned()))
        })
        .max_by(|a, b| a.0.cmp_precedence(&b.0))
        .map(|(_, tag)| tag)
}

/// A source returns bytes only after verification. The app decides when to launch.
pub trait UpdateSource: Send + Sync {
    fn latest(&self) -> Result<Option<Release>, String>;
    /// The newest release of either kind; the stable one where a source has no other.
    fn latest_beta(&self) -> Result<Option<Release>, String> {
        self.latest()
    }
    fn download(&self, release: &Release) -> Result<Vec<u8>, String>;
    fn install(&self, bytes: Vec<u8>) -> Result<(), String>;
}

pub struct GitHubReleases {
    public_key: PublicKey,
}

impl GitHubReleases {
    pub fn new() -> Result<Self, String> {
        if !cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            return Err(tr("In-app updates are available for Windows x64").into());
        }
        let public_key = decode_key(PUBLIC_KEY)
            .map_err(|_| tr("Updates are unavailable in this build").to_owned())?;
        Ok(Self { public_key })
    }
}

impl UpdateSource for GitHubReleases {
    fn latest(&self) -> Result<Option<Release>, String> {
        let manifest = fetch(MANIFEST_URL, MANIFEST_LIMIT, Duration::from_secs(30))
            .map_err(|e| crate::tr!("Couldn't check GitHub for updates: {}", e))?;
        parse_manifest(&manifest, false)
    }

    fn latest_beta(&self) -> Result<Option<Release>, String> {
        let failed = |e: String| crate::tr!("Couldn't check GitHub for updates: {}", e);
        let list =
            fetch(RELEASE_LIST, MANIFEST_LIMIT * 4, Duration::from_secs(30)).map_err(failed)?;
        let Some(tag) = newest_tag(&list) else {
            return Ok(None);
        };
        let manifest = fetch(
            &format!("{RELEASES}/download/{tag}/latest.json"),
            MANIFEST_LIMIT,
            Duration::from_secs(30),
        )
        .map_err(failed)?;
        parse_manifest(&manifest, true)
    }

    fn download(&self, release: &Release) -> Result<Vec<u8>, String> {
        let bytes = fetch(
            &release.installer_url(),
            INSTALLER_LIMIT,
            Duration::from_secs(15 * 60),
        )
        .map_err(|e| crate::tr!("Couldn't download the update: {}", e))?;
        verify(&self.public_key, release, &bytes)?;
        Ok(bytes)
    }

    fn install(&self, bytes: Vec<u8>) -> Result<(), String> {
        start_installer(&bytes).map_err(|e| crate::tr!("Couldn't start the installer: {}", e))
    }
}

fn fetch(url: &str, limit: u64, timeout: Duration) -> Result<Vec<u8>, String> {
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(timeout))
        .user_agent(format!(
            "{}/{}",
            crate::brand::NAME,
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .new_agent();
    agent
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

fn parse_manifest(bytes: &[u8], beta: bool) -> Result<Option<Release>, String> {
    let manifest: RemoteRelease = serde_json::from_slice(bytes)
        .map_err(|e| crate::tr!("The update information is invalid: {}", e))?;
    if !should_offer(&manifest.version, beta) {
        return Ok(None);
    }
    let release = Release {
        version: manifest.version.clone(),
        notes: manifest.notes.clone().unwrap_or_default(),
        signature: manifest
            .signature(TARGET)
            .map_err(|e| e.to_string())?
            .clone(),
    };
    if !matches!(manifest.format(TARGET), Ok(UpdateFormat::Nsis))
        || !manifest
            .download_url(TARGET)
            .is_ok_and(|url| url.as_str() == release.installer_url())
    {
        return Err(
            tr("The update information does not point to RimHub's Windows installer").into(),
        );
    }
    Ok(Some(release))
}

fn decode_key(encoded: &str) -> Result<PublicKey, minisign_verify::Error> {
    let bytes = STANDARD
        .decode(encoded.trim())
        .map_err(|_| minisign_verify::Error::InvalidEncoding)?;
    let key = std::str::from_utf8(&bytes).map_err(|_| minisign_verify::Error::InvalidEncoding)?;
    PublicKey::decode(key)
}

fn verify(key: &PublicKey, release: &Release, bytes: &[u8]) -> Result<(), String> {
    let invalid = || tr("The installer signature doesn't match this RimHub release").to_owned();
    let signature = STANDARD.decode(&release.signature).map_err(|_| invalid())?;
    let signature = std::str::from_utf8(&signature).map_err(|_| invalid())?;
    let signature = Signature::decode(signature).map_err(|_| invalid())?;
    key.verify(bytes, &signature, false)
        .map_err(|_| invalid())?;
    // cargo-packager signs the filename too. An older signed installer cannot pass as a new one.
    let filename = format!("file:{}", release.installer_name());
    if signature
        .trusted_comment()
        .split_once('\t')
        .map(|(_, file)| file)
        != Some(filename.as_str())
    {
        return Err(invalid());
    }
    Ok(())
}

fn start_installer(bytes: &[u8]) -> std::io::Result<()> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| std::io::Error::other("Windows app data folder is unavailable"))?;
    let folder = PathBuf::from(base)
        .join(crate::brand::FOLDER)
        .join("updates");
    std::fs::create_dir_all(&folder)?;
    // Serialize staging and launch across windows. A running installer keeps its executable open.
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("install.lock"))?;
    lock.try_lock().map_err(std::io::Error::from)?;
    let mut staged = tempfile::NamedTempFile::new_in(&folder)?;
    staged.write_all(bytes)?;
    let installer = folder.join("RimHub-update-setup.exe");
    drop(staged.persist(&installer)?);
    if let Err(error) = std::process::Command::new(&installer).spawn() {
        let _ = std::fs::remove_file(&installer);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_offers_newer_stable_versions() {
        let current = current_version();
        assert!(!should_offer(&current, false));
        assert!(!should_offer(&Version::parse("0.0.0").unwrap(), false));
        assert!(!should_offer(
            &Version::parse("9000.0.0-beta.1").unwrap(),
            false
        ));
        assert!(should_offer(&Release::demo().version, false));
    }

    #[test]
    fn beta_takes_the_newest_published_release_of_either_kind() {
        let list = br#"[
            {"tag_name":"v9000.1.0","draft":true,"assets":[{"name":"latest.json"}]},
            {"tag_name":"v9000.0.0-beta.2","draft":false,"assets":[{"name":"latest.json"}]},
            {"tag_name":"v8999.0.0","draft":false,"assets":[{"name":"latest.json"}]},
            {"tag_name":"v9001.0.0","draft":false,"assets":[]}
        ]"#;
        assert_eq!(newest_tag(list).as_deref(), Some("v9000.0.0-beta.2"));
        let beta = Version::parse("9000.0.0-beta.2").unwrap();
        assert!(should_offer(&beta, true));
        assert_eq!(newest_tag(b"not json"), None);
    }

    #[test]
    fn accepts_only_the_signed_installer_for_the_manifest_version() {
        let manifest = include_bytes!("../tests/fixtures/update/latest.json");
        let payload = include_bytes!("../tests/fixtures/update/payload.bin");
        let key = decode_key(include_str!("../tests/fixtures/update/test.key.pub")).unwrap();
        let mut release = parse_manifest(manifest, false).unwrap().unwrap();
        assert_eq!(release.version, Version::new(9000, 0, 0));
        assert!(release.notes.contains("Test release"));
        assert_eq!(
            release.signature,
            include_str!("../tests/fixtures/update/payload.bin.sig").trim()
        );
        verify(&key, &release, payload).unwrap();
        assert!(verify(&key, &release, b"tampered").is_err());
        release.version.patch += 1;
        assert!(verify(&key, &release, payload).is_err());
        release.signature.clear();
        assert!(verify(&key, &release, payload).is_err());
        let foreign = String::from_utf8_lossy(manifest).replace("github.com", "example.com");
        assert!(parse_manifest(foreign.as_bytes(), false).is_err());
    }
}
