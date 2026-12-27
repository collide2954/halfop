//! The passwords of the networks, in the keyring of the user.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use halfop_link::Password;

/// What a password is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// The account of the user on a network.
    Login { network: String },
    /// A channel that lets nobody in without it.
    Channel { network: String, channel: String },
}

impl Owner {
    pub fn login(network: &str) -> Self {
        Self::Login { network: network.to_owned() }
    }

    /// All spellings of a channel have the same password.
    pub fn channel(network: &str, channel: &str) -> Self {
        Self::Channel { network: network.to_owned(), channel: channel.to_lowercase() }
    }

    /// What finds the password in the keyring. A search for a login must not find a channel.
    fn attributes(&self) -> HashMap<&'static str, String> {
        let application = (APPLICATION.0, APPLICATION.1.to_owned());
        match self {
            Self::Login { network } => HashMap::from([application, ("network", network.clone())]),
            Self::Channel { network, channel } => HashMap::from([
                application,
                (CHANNEL_NETWORK, network.clone()),
                (CHANNEL, channel.clone()),
            ]),
        }
    }

    /// The name that the user reads in a program for the keyring.
    fn label(&self) -> String {
        match self {
            Self::Login { network } => format!("Halfop: {network}"),
            Self::Channel { network, channel } => format!("Halfop: {channel} on {network}"),
        }
    }
}

/// The storage of the passwords.
#[derive(Clone, Debug)]
pub enum Secrets {
    Keyring,
    /// Only in the memory of this process, for tests.
    Memory(Arc<Mutex<HashMap<Owner, Password>>>),
}

/// All passwords of Halfop have this.
const APPLICATION: (&str, &str) = ("application", "io.github.collide2954.Halfop");

/// The attributes for the password of a channel.
const CHANNEL_NETWORK: &str = "channel-network";
const CHANNEL: &str = "channel";

/// Finds the passwords of all channels of a network.
fn channels_of(network: &str) -> HashMap<&'static str, String> {
    HashMap::from([
        (APPLICATION.0, APPLICATION.1.to_owned()),
        (CHANNEL_NETWORK, network.to_owned()),
    ])
}

impl Secrets {
    pub fn in_memory() -> Self {
        Self::Memory(Arc::default())
    }

    /// Reads a password. It waits for a keyring that is still locked, for example after an automatic login.
    pub async fn load(&self, owner: &Owner) -> Result<Option<Password>, String> {
        match self {
            Self::Memory(map) => {
                Ok(map.lock().unwrap_or_else(PoisonError::into_inner).get(owner).cloned())
            }
            Self::Keyring => load(owner).await.map_err(|error| error.to_string()),
        }
    }

    pub async fn store(&self, owner: &Owner, password: Password) -> Result<(), String> {
        match self {
            Self::Memory(map) => {
                map.lock().unwrap_or_else(PoisonError::into_inner).insert(owner.clone(), password);
                Ok(())
            }
            Self::Keyring => store(owner, password).await.map_err(|error| error.to_string()),
        }
    }

    pub async fn delete(&self, owner: &Owner) -> Result<(), String> {
        match self {
            Self::Memory(map) => {
                map.lock().unwrap_or_else(PoisonError::into_inner).remove(owner);
                Ok(())
            }
            Self::Keyring => delete(owner).await.map_err(|error| error.to_string()),
        }
    }

    /// The channels of a network that have a password here.
    pub async fn channels(&self, network: &str) -> Result<Vec<Owner>, String> {
        match self {
            Self::Memory(map) => {
                let map = map.lock().unwrap_or_else(PoisonError::into_inner);
                let is_there = |owner: &&Owner| matches!(owner, Owner::Channel { network: other, .. } if other == network);
                Ok(map.keys().filter(is_there).cloned().collect())
            }
            Self::Keyring => channels(network).await.map_err(|error| error.to_string()),
        }
    }

    /// Deletes the passwords of all networks, also of those that the settings no longer have.
    pub async fn delete_all(&self) -> Result<(), String> {
        match self {
            Self::Memory(map) => {
                map.lock().unwrap_or_else(PoisonError::into_inner).clear();
                Ok(())
            }
            Self::Keyring => delete_all().await.map_err(|error| error.to_string()),
        }
    }
}

async fn load(owner: &Owner) -> oo7::Result<Option<Password>> {
    let keyring = oo7::Keyring::new().await?;
    if matches!(owner, Owner::Channel { .. })
        && let Ok(items) = keyring.search_items(&owner.attributes()).await
        && items.is_empty()
    {
        // A locked keyring says this too, so the question for the password does not wait for it.
        return Ok(None);
    }
    let pause = std::time::Duration::from_secs(5);
    while keyring.is_locked().await? {
        tokio::time::sleep(pause).await;
    }
    let items = keyring.search_items(&owner.attributes()).await?;
    let Some(item) = items.first() else { return Ok(None) };
    let secret = item.secret().await?;
    Ok(Some(Password(String::from_utf8_lossy(secret.as_bytes()).into_owned())))
}

async fn channels(network: &str) -> oo7::Result<Vec<Owner>> {
    let keyring = oo7::Keyring::new().await?;
    let mut owners = Vec::new();
    for item in keyring.search_items(&channels_of(network)).await? {
        if let Some(channel) = item.attributes().await?.remove(CHANNEL) {
            owners.push(Owner::Channel { network: network.to_owned(), channel });
        }
    }
    Ok(owners)
}

async fn store(owner: &Owner, password: Password) -> oo7::Result<()> {
    let keyring = oo7::Keyring::new().await?;
    // The user just typed the password, so a question for the keyring is no surprise.
    keyring.unlock().await?;
    keyring.create_item(&owner.label(), &owner.attributes(), password.0, true).await
}

async fn delete_all() -> oo7::Result<()> {
    let keyring = oo7::Keyring::new().await?;
    let all = HashMap::from([APPLICATION]);
    if keyring.search_items(&all).await?.is_empty() {
        return Ok(());
    }
    // The user just asked for this, so a question for the keyring is no surprise.
    keyring.unlock().await?;
    keyring.delete(&all).await
}

async fn delete(owner: &Owner) -> oo7::Result<()> {
    oo7::Keyring::new().await?.delete(&owner.attributes()).await
}
