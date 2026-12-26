// SPDX-License-Identifier: MIT OR Apache-2.0
//! DEC-029: hold only the public settings and the active directory generation.
//! Credentials move directly to the network actor and are never read from disk.
use super::*;
use crate::dto::CoordState;

#[derive(Default)]
pub(super) struct CoordSettings {
    pub(super) generation: u64,
    enabled: bool,
    addr: String,
    partition: String,
    state: CoordState,
    error: Option<&'static str>,
}

impl CoordSettings {
    pub(super) async fn restore(storage: &Storage, net: &mut NetNode) -> Self {
        let history = storage.history();
        let mut config = Self::default();
        if let Ok(Some(PreferenceValue::CoordServerAddr(addr))) =
            history.get_preference(PreferenceKey::CoordServerAddr).await
        {
            config.addr = addr;
        }
        if let Ok(Some(PreferenceValue::CoordPartition(partition))) =
            history.get_preference(PreferenceKey::CoordPartition).await
        {
            config.partition = partition;
        }
        if !config.addr.is_empty()
            && !config.partition.is_empty()
            && let Ok(Some(PreferenceValue::CoordServerEnabled(true))) = history
                .get_preference(PreferenceKey::CoordServerEnabled)
                .await
        {
            config.enabled = true;
            config.generation = 1;
            if config.apply(net, None).await.is_err() {
                config.update(Some("unavailable"));
            }
        }
        config
    }

    async fn apply(&mut self, net: &mut NetNode, token: Option<String>) -> Result<(), CoreError> {
        let endpoint =
            if self.enabled {
                self.state = CoordState::Connecting;
                Some(self.addr.parse::<SocketAddr>().map_err(|_| {
                    CoreError::new(ErrorCode::ProtocolViolation, "coord_server_addr")
                })?)
            } else {
                None
            };
        net.configure_coord_server(self.generation, endpoint, self.partition.clone(), token)
            .await
            .map_err(net_error)
    }

    pub(super) fn update(&mut self, error: Option<&'static str>) {
        self.state = if error.is_some() {
            CoordState::Error
        } else {
            CoordState::Connected
        };
        self.error = error;
    }

    pub(super) fn preference(&self, key: PreferenceKey) -> Option<PreferenceValue> {
        match key {
            PreferenceKey::CoordServerEnabled => {
                Some(PreferenceValue::CoordServerEnabled(self.enabled))
            }
            PreferenceKey::CoordServerAddr => {
                Some(PreferenceValue::CoordServerAddr(self.addr.clone()))
            }
            PreferenceKey::CoordPartition => {
                Some(PreferenceValue::CoordPartition(self.partition.clone()))
            }
            _ => None,
        }
    }

    pub(super) fn event(&self) -> CoreEvent {
        CoreEvent::CoordServerStatusChanged {
            enabled: self.enabled,
            addr: self.addr.clone(),
            partition: self.partition.clone(),
            state: self.state,
            error: self.error.map(str::to_owned),
        }
    }
}

impl CoreRuntime {
    pub(super) async fn configure_coord(
        &mut self,
        enabled: bool,
        addr: String,
        partition: String,
        token: Option<String>,
    ) -> Result<(), CoreError> {
        let net = self
            .net
            .as_mut()
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "network closed"))?;
        let history = self
            .storage
            .as_ref()
            .ok_or_else(|| CoreError::new(ErrorCode::HistoryStoreCorrupt, "history unavailable"))?
            .history();
        let generation = self
            .coord
            .generation
            .checked_add(1)
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "coord generation exhausted"))?;
        history
            .save_coord_server(enabled, addr.clone(), partition.clone())
            .await
            .map_err(|_| {
                CoreError::new(
                    ErrorCode::HistoryStoreCorrupt,
                    "coord preferences unavailable",
                )
            })?;
        self.coord = CoordSettings {
            generation,
            enabled,
            addr,
            partition,
            ..CoordSettings::default()
        };
        let outcome = self.coord.apply(net, token).await;
        if enabled && outcome.is_err() {
            self.coord.update(Some("unavailable"));
        }
        self.publish_event(self.coord.event()).await?;
        outcome
    }
}
