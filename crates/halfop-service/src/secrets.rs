//! The passwords of the networks, in the keyring of the user.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use halfop_link::Password;

/// The storage of the passwords.
#[derive(Clone, Debug)]
pub enum Secrets {
    Keyring,
    /// Only in the memory of this process, for tests.
    Memory(Arc<Mutex<HashMap<String, Password>>>),
}

fn attributes(network: &str) -> HashMap<&'static str, String> {
    HashMap::from([
        ("application", "io.github.collide2954.Halfop".to_owned()),
        ("network", network.to_owned()),
    ])
}

impl Secrets {
    pub fn in_memory() -> Self {
        Self::Memory(Arc::default())
    }

    /// Reads a password. It waits for a keyring that is still locked, for example after an automatic login.
    pub async fn load(&self, network: &str) -> Result<Option<Password>, String> {
        match self {
            Self::Memory(map) => {
                Ok(map.lock().unwrap_or_else(PoisonError::into_inner).get(network).cloned())
            }
            Self::Keyring => load(network).await.map_err(|error| error.to_string()),
        }
    }

    pub async fn store(&self, network: &str, password: Password) -> Result<(), String> {
        match self {
            Self::Memory(map) => {
                map.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(network.to_owned(), password);
                Ok(())
            }
            Self::Keyring => store(network, password).await.map_err(|error| error.to_string()),
        }
    }

    pub async fn delete(&self, network: &str) -> Result<(), String> {
        match self {
            Self::Memory(map) => {
                map.lock().unwrap_or_else(PoisonError::into_inner).remove(network);
                Ok(())
            }
            Self::Keyring => delete(network).await.map_err(|error| error.to_string()),
        }
    }
}

async fn load(network: &str) -> oo7::Result<Option<Password>> {
    let keyring = oo7::Keyring::new().await?;
    let pause = std::time::Duration::from_secs(5);
    while keyring.is_locked().await? {
        tokio::time::sleep(pause).await;
    }
    let items = keyring.search_items(&attributes(network)).await?;
    let Some(item) = items.first() else { return Ok(None) };
    let secret = item.secret().await?;
    Ok(Some(Password(String::from_utf8_lossy(secret.as_bytes()).into_owned())))
}

async fn store(network: &str, password: Password) -> oo7::Result<()> {
    let keyring = oo7::Keyring::new().await?;
    // The user just typed the password, so a question for the keyring is no surprise.
    keyring.unlock().await?;
    let label = format!("Halfop: {network}");
    keyring.create_item(&label, &attributes(network), password.0, true).await
}

async fn delete(network: &str) -> oo7::Result<()> {
    oo7::Keyring::new().await?.delete(&attributes(network)).await
}
