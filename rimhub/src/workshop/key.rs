//! The Steam Web API key, kept as RimStack keeps it: in the system's credential store (Windows'
//! Credential Manager, the macOS Keychain, the Secret Service), never in a file, a log, the
//! status bar or `--describe`. Only a flag in `settings.json` says one was kept, so the store is
//! asked only when there is something to find. Every ask runs off the window's thread, and a
//! store that never answers costs a wait, not the window.
//!
//! [`Watch`] sits between the Steam source and the network and remembers a refusal (401 or 403),
//! so a refused key falls back to the database and says why, as in RimStack.

use crate::language::tr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rimstack_core::rimworld::steamapi::{ApiKey, Call};
use rimstack_core::sources::browse::{Failure, Transport};
use serde_json::Value;

/// What the key is kept under: the app's own name, as RimStack keeps its under its own.
const NAME: &str = "Steam Web API key";

/// Longer than a keyring takes to be unlocked by its owner; shorter than a missing service that
/// never answers.
const PATIENCE: Duration = Duration::from_secs(30);

pub trait Vault: Send + Sync {
    /// `Ok(None)` when the store works and holds no key.
    fn get(&self) -> Result<Option<String>, String>;
    fn set(&self, secret: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
    /// The key RimStack kept under its own name, read and never written: what a player moving
    /// from RimStack already gave it. `Ok(None)` when there's none.
    fn rimstacks(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// Held for this run only: made-up mode and tests.
#[derive(Default)]
pub struct Memory {
    held: Mutex<Option<String>>,
    /// Stands for RimStack's entry: read only.
    theirs: Option<String>,
}

impl Memory {
    /// A store where RimStack kept `secret` and RimHub nothing yet.
    #[cfg(test)]
    pub fn with_rimstacks(secret: &str) -> Memory {
        Memory {
            theirs: Some(secret.to_string()),
            ..Memory::default()
        }
    }
}

/// RimStack's `settings.json` says it kept a key (`steamKeyKept`), so its entry is worth asking
/// for. Small, and read once before the window opens, as RimHub's own settings are.
pub fn rimstack_kept() -> bool {
    use rimstack_core::kept::settings::{Settings, Switch};
    use rimstack_core::rimworld::paths;
    let env = &paths::from_environment;
    let home = paths::home(env);
    if home.as_os_str().is_empty() {
        return false;
    }
    let (config, _) = paths::app_dirs(paths::Os::running(), &home, env);
    let file = config.join("RimStack").join("settings.json");
    file.is_file() && Settings::read(&file).switch(Switch::SteamKeyKept)
}

impl Vault for Memory {
    fn get(&self) -> Result<Option<String>, String> {
        Ok(self.held.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn rimstacks(&self) -> Result<Option<String>, String> {
        Ok(self.theirs.clone())
    }

    fn set(&self, secret: &str) -> Result<(), String> {
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) = Some(secret.to_string());
        Ok(())
    }

    fn delete(&self) -> Result<(), String> {
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

fn unavailable() -> String {
    tr("No credential store is available to keep the key in").into()
}

#[cfg(target_os = "linux")]
fn open() -> keyring_core::Result<Arc<keyring_core::api::CredentialStore>> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

#[cfg(target_os = "macos")]
fn open() -> keyring_core::Result<Arc<keyring_core::api::CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(target_os = "windows")]
fn open() -> keyring_core::Result<Arc<keyring_core::api::CredentialStore>> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn open() -> keyring_core::Result<Arc<keyring_core::api::CredentialStore>> {
    Err(keyring_core::Error::NotSupportedByStore(
        tr("no credential store on this system").to_string(),
    ))
}

fn entry() -> keyring_core::Result<keyring_core::Entry> {
    entry_for(NAME)
}

fn entry_for(account: &str) -> keyring_core::Result<keyring_core::Entry> {
    open()?.build(crate::brand::NAME, account, None)
}

/// RimStack's entry: its own name as the service, the same key name. Only ever read.
fn rimstacks_entry() -> keyring_core::Result<keyring_core::Entry> {
    open()?.build("RimStack", NAME, None)
}

/// The system's store. Callers are already off the window's thread; each ask still runs on a
/// thread of its own so a store that never answers can be given up on.
pub struct System;

fn within<T: Send + 'static>(
    ask: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let locale = crate::language::current_locale();
    let started = std::thread::Builder::new()
        .name("credential store".into())
        .spawn(move || {
            crate::language::install(Some(locale));
            let _ = tx.send(ask());
        });
    if started.is_err() {
        return Err(unavailable());
    }
    rx.recv_timeout(PATIENCE)
        .unwrap_or_else(|_| Err(tr("The credential store did not answer").into()))
}

/// Never the problem's own text: a store's error could, in principle, echo what it was given.
fn failed(_: &keyring_core::Error) -> String {
    unavailable()
}

impl Vault for System {
    fn get(&self) -> Result<Option<String>, String> {
        within(|| match entry().and_then(|e| e.get_password()) {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(problem) => Err(failed(&problem)),
        })
    }

    fn set(&self, secret: &str) -> Result<(), String> {
        let secret = secret.to_string();
        within(move || {
            entry()
                .and_then(|e| e.set_password(&secret))
                .map_err(|p| failed(&p))
        })
    }

    fn rimstacks(&self) -> Result<Option<String>, String> {
        within(|| match rimstacks_entry().and_then(|e| e.get_password()) {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(problem) => Err(failed(&problem)),
        })
    }

    fn delete(&self) -> Result<(), String> {
        within(|| match entry().and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(problem) => Err(failed(&problem)),
        })
    }
}

/// A key of the AI assistant, kept in the same store under its own account (`assistant:<backend>`,
/// service `RimHub`): never in a file, a log or `--describe`.
pub struct Account(pub String);

impl Account {
    pub fn assistant(backend: &str) -> Account {
        Account(format!("assistant:{backend}"))
    }
}

impl Vault for Account {
    fn get(&self) -> Result<Option<String>, String> {
        let name = self.0.clone();
        within(
            move || match entry_for(&name).and_then(|e| e.get_password()) {
                Ok(secret) => Ok(Some(secret)),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(problem) => Err(failed(&problem)),
            },
        )
    }

    fn set(&self, secret: &str) -> Result<(), String> {
        let (name, secret) = (self.0.clone(), secret.to_string());
        within(move || {
            entry_for(&name)
                .and_then(|e| e.set_password(&secret))
                .map_err(|p| failed(&p))
        })
    }

    fn delete(&self) -> Result<(), String> {
        let name = self.0.clone();
        within(
            move || match entry_for(&name).and_then(|e| e.delete_credential()) {
                Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
                Err(problem) => Err(failed(&problem)),
            },
        )
    }
}

/// Passes calls through and remembers how the last one failed, and whether Steam ever refused
/// the key.
pub struct Watch {
    inner: Arc<dyn Transport>,
    refused: AtomicBool,
    last: Mutex<Option<Failure>>,
}

impl Watch {
    pub fn new(inner: Arc<dyn Transport>) -> Watch {
        Watch {
            inner,
            refused: AtomicBool::new(false),
            last: Mutex::new(None),
        }
    }

    pub fn refused(&self) -> bool {
        self.refused.load(Ordering::Relaxed)
    }

    /// A new key: what the old one got is forgotten.
    pub fn forgive(&self) {
        self.refused.store(false, Ordering::Relaxed);
        self.forget();
    }

    pub fn forget(&self) {
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn take(&self) -> Option<Failure> {
        self.last.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Transport for Watch {
    fn call(&self, call: Call, args: &Value, key: &ApiKey) -> Result<String, Failure> {
        let answer = self.inner.call(call, args, key);
        if let Err(failure) = &answer {
            if matches!(failure, Failure::Status(401 | 403)) {
                self.refused.store(true, Ordering::Relaxed);
            }
            *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(*failure);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Refusing;

    impl Transport for Refusing {
        fn call(&self, _: Call, _: &Value, _: &ApiKey) -> Result<String, Failure> {
            Err(Failure::Status(403))
        }
    }

    #[test]
    fn a_refusal_is_remembered_until_forgiven() {
        let watch = Watch::new(Arc::new(Refusing));
        let key = ApiKey::new("SECRET").unwrap();
        assert!(watch.call(Call::QueryFiles, &Value::Null, &key).is_err());
        assert!(watch.refused());
        assert_eq!(watch.take(), Some(Failure::Status(403)));
        assert_eq!(watch.take(), None);
        watch.forgive();
        assert!(!watch.refused());
    }

    #[test]
    fn memory_keeps_and_forgets() {
        let vault = Memory::default();
        assert_eq!(vault.get(), Ok(None));
        vault.set("abc").unwrap();
        assert_eq!(vault.get(), Ok(Some("abc".into())));
        vault.delete().unwrap();
        assert_eq!(vault.get(), Ok(None));
    }
}
