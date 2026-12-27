//! Servers that take only encrypted connections, which the standard calls strict transport security.
//!
//! The rule of such a server is stronger than the settings of the user, and there are no exceptions.

use halfop_irc::Moment;
use halfop_link::NetworkSettings;

use super::Hub;
use crate::store::EncryptionRule;

/// How Halfop reaches a server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Way {
    pub host: String,
    pub port: u16,
    pub is_encrypted: bool,
}

/// A name of a server that is equal for all its spellings.
fn key(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

impl Hub {
    /// The way for the next connection of a network.
    pub(super) fn way(&self, index: usize) -> Way {
        let network = &self.networks[index];
        let NetworkSettings { host, port, tls, .. } = network.settings.clone();
        let demand = network.demand.or_else(|| self.encrypted_port(&host)).filter(|_| !tls);
        Way { host, port: demand.unwrap_or(port), is_encrypted: tls || demand.is_some() }
    }

    fn encrypted_port(&self, host: &str) -> Option<u16> {
        let rule = self.rules.get(&key(host))?;
        (rule.until > self.now.time.as_second()).then_some(rule.port)
    }

    /// Why a network cannot have these settings.
    pub(super) fn breaks_rule(&self, settings: &NetworkSettings) -> Option<String> {
        self.encrypted_port(&settings.host).filter(|_| !settings.tls)?;
        Some(format!("{} allows only encrypted connections", settings.host))
    }

    /// A server without encryption sent the user to its encrypted port.
    pub(super) fn must_encrypt(&mut self, index: usize, port: u16, now: Moment) {
        let name = &self.networks[index].settings.name;
        tracing::info!("{name}: the server allows only encrypted connections, on port {port}");
        self.disconnect(index, now);
        self.networks[index].demand = Some(port);
        self.connect(index, now);
    }

    /// The server takes only encrypted connections for this time.
    pub(super) fn only_encrypted(&mut self, index: usize, seconds: u64, now: Moment) {
        let network = &mut self.networks[index];
        let seconds = i64::try_from(seconds).unwrap_or(i64::MAX);
        network.rule = Some(seconds).filter(|seconds| *seconds > 0);
        if network.rule.is_some() {
            self.renew_rule(index, now);
            self.follow_rule(index);
        } else {
            let host = key(&network.way.host);
            if self.rules.remove(&host).is_some() {
                self.save_rule(&host, None);
            }
        }
    }

    /// The time of a rule starts again with each connection, and with the end of it.
    pub(super) fn renew_rule(&mut self, index: usize, now: Moment) {
        let network = &self.networks[index];
        let Some(seconds) = network.rule else { return };
        let until = now.time.as_second().saturating_add(seconds);
        let rule = EncryptionRule { port: network.way.port, seconds, until };
        let host = key(&network.way.host);
        self.rules.insert(host.clone(), rule);
        self.save_rule(&host, Some(rule));
    }

    fn save_rule(&self, host: &str, rule: Option<EncryptionRule>) {
        if let Err(error) = self.store.set_encryption_rule(host, rule) {
            tracing::warn!(%error, "the rule of a server cannot be saved");
        }
    }

    /// The settings get the encrypted port, so that they say what is true.
    fn follow_rule(&mut self, index: usize) {
        let network = &mut self.networks[index];
        if network.settings.tls || network.settings.host != network.way.host {
            return;
        }
        let settings =
            NetworkSettings { port: network.way.port, tls: true, ..network.settings.clone() };
        match self.file.set_network(settings.clone()) {
            Ok(()) => network.settings = settings,
            Err(error) => tracing::warn!(%error, "the settings keep the port without encryption"),
        }
    }
}
