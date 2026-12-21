//! OS credential-store access, shared by every feature that holds a secret.
//!
//! Accounts are namespaced by the caller (`plugin:<id>:<key>`, with the key
//! list uninstall reads at `plugin-keys:<id>`,
//! `calendar:google:refresh_token`) so one feature can never read another's
//! secret by guessing a key. Nothing here ever logs a value.

const KEYRING_SERVICE: &str = "Moldavite";

/// Indirection so callers can be tested without touching the real keychain.
pub(crate) trait SecretStore {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, value: &str) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<(), String>;
}

pub(crate) struct KeychainSecretStore;

/// Opens the store keyring 3 used on this platform, configured so that every
/// secret it wrote is found under the same name:
///
/// - macOS: the login keychain, a generic password with service and account.
/// - iOS: the app's keychain, a generic password with service and account.
/// - Windows: Credential Manager, a generic credential named `account.service`.
/// - Linux: keyutils, `keyring-rs:account@service` in the session keyring,
///   linked into the persistent keyring.
///
/// Other platforms have no store; keyring 3 kept nothing there either.
fn open_store() -> Result<(), String> {
    static STORE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| {
            #[cfg(target_os = "macos")]
            let store = apple_native_keyring_store::keychain::Store::new();
            #[cfg(target_os = "ios")]
            let store = apple_native_keyring_store::protected::Store::new();
            #[cfg(target_os = "windows")]
            let store = windows_native_keyring_store::Store::new();
            #[cfg(target_os = "linux")]
            let store = linux_keyutils_keyring_store::Store::new_with_configuration(
                &std::collections::HashMap::from([("prefix", "keyring-rs:")]),
            );
            #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "windows",
                target_os = "linux"
            ))]
            {
                keyring_core::set_default_store(
                    store.map_err(|e| format!("could not open the credential store: {e}"))?,
                );
                Ok(())
            }
            #[cfg(not(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "windows",
                target_os = "linux"
            )))]
            Err("no credential store on this platform".to_string())
        })
        .clone()
}

impl KeychainSecretStore {
    fn entry(account: &str) -> Result<keyring_core::Entry, String> {
        open_store().map_err(|e| format!("could not access secret: {e}"))?;
        keyring_core::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| format!("could not access secret: {e}"))
    }
}

impl SecretStore for KeychainSecretStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match Self::entry(account)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("could not read secret: {e}")),
        }
    }

    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        Self::entry(account)?
            .set_password(value)
            .map_err(|e| format!("could not save secret: {e}"))
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("could not delete secret: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    /// A secret must keep the name keyring 3 gave it, or saved tokens and
    /// plugin keys stop being found. Building an entry does not touch the
    /// store. (Windows' credential type is private; its `account.service`
    /// name is the store's documented default.)
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn secrets_keep_the_names_keyring_3_wrote() {
        super::open_store().unwrap();
        let entry =
            keyring_core::Entry::new(super::KEYRING_SERVICE, "calendar:google:refresh_token")
                .unwrap();
        #[cfg(target_os = "macos")]
        {
            let cred: &apple_native_keyring_store::keychain::Cred =
                entry.as_any().downcast_ref().unwrap();
            assert_eq!(cred.domain.to_string(), "User");
            assert_eq!(cred.service, "Moldavite");
            assert_eq!(cred.account, "calendar:google:refresh_token");
        }
        #[cfg(target_os = "linux")]
        {
            let cred: &linux_keyutils_keyring_store::Cred = entry.as_any().downcast_ref().unwrap();
            assert_eq!(
                cred.description,
                "keyring-rs:calendar:google:refresh_token@Moldavite"
            );
        }
    }
}
