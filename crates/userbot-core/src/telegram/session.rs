use std::sync::{Arc, Mutex};

use grammers_session::types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_session::{BoxFuture, Session, SessionData};

use crate::error::CoreError;
use crate::telegram::session_store::{SessionBlob, SessionStore};

#[derive(Debug, thiserror::Error)]
pub enum PersistentSessionError {
    #[error("verrou de session empoisonné")]
    Poisoned,
    #[error("persistance de session impossible : {0}")]
    Persist(String),
}

impl From<CoreError> for PersistentSessionError {
    fn from(err: CoreError) -> Self {
        Self::Persist(err.to_string())
    }
}

pub struct PersistentSession {
    data: Mutex<SessionData>,
    store: Arc<dyn SessionStore>,
}

impl PersistentSession {
    pub async fn load(store: Arc<dyn SessionStore>) -> Result<Self, CoreError> {
        let data = match store.load().await? {
            Some(blob) => blob.to_session_data()?,
            None => SessionData::default(),
        };
        Ok(Self {
            data: Mutex::new(data),
            store,
        })
    }

    pub async fn persist_now(&self) -> Result<(), PersistentSessionError> {
        let snapshot = {
            let guard = self
                .data
                .lock()
                .map_err(|_| PersistentSessionError::Poisoned)?;
            SessionBlob::from_session_data(&guard)?
        };
        self.store.save(&snapshot).await?;
        Ok(())
    }

    pub async fn snapshot(&self) -> Result<SessionBlob, PersistentSessionError> {
        let guard = self
            .data
            .lock()
            .map_err(|_| PersistentSessionError::Poisoned)?;
        Ok(SessionBlob::from_session_data(&guard)?)
    }

    async fn persist_snapshot(&self, snapshot: SessionBlob) -> Result<(), PersistentSessionError> {
        self.store.save(&snapshot).await?;
        Ok(())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, SessionData>, PersistentSessionError> {
        self.data
            .lock()
            .map_err(|_| PersistentSessionError::Poisoned)
    }
}

impl Session for PersistentSession {
    type Error = PersistentSessionError;

    fn home_dc_id(&self) -> Result<i32, Self::Error> {
        Ok(self.lock()?.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            let snapshot = {
                let mut data = self.lock()?;
                data.home_dc = dc_id;
                SessionBlob::from_session_data(&data)?
            };
            self.persist_snapshot(snapshot).await
        })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, Self::Error> {
        Ok(self.lock()?.dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), Self::Error>> {
        let dc_option = dc_option.clone();
        Box::pin(async move {
            let snapshot = {
                let mut data = self.lock()?;
                data.dc_options.insert(dc_option.id, dc_option);
                SessionBlob::from_session_data(&data)?
            };
            self.persist_snapshot(snapshot).await
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, Self::Error>> {
        Box::pin(async move {
            let data = self.lock()?;
            if peer.bot_api_dialog_id().is_none() {
                return Ok(data
                    .peer_infos
                    .values()
                    .find(|info| {
                        matches!(
                            info,
                            PeerInfo::User {
                                is_self: Some(true),
                                ..
                            }
                        )
                    })
                    .cloned());
            }
            Ok(data.peer_infos.get(&peer).cloned())
        })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            let snapshot = {
                let mut data = self.lock()?;
                if let Some(existing) = data.peer_infos.get_mut(&peer.id()) {
                    existing.extend_info(&peer);
                } else {
                    data.peer_infos.insert(peer.id(), peer);
                }
                SessionBlob::from_session_data(&data)?
            };
            self.persist_snapshot(snapshot).await
        })
    }

    fn cache_peers(&self, peers: Vec<PeerInfo>) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            if peers.is_empty() {
                return Ok(());
            }
            let snapshot = {
                let mut data = self.lock()?;
                for peer in peers {
                    if let Some(existing) = data.peer_infos.get_mut(&peer.id()) {
                        existing.extend_info(&peer);
                    } else {
                        data.peer_infos.insert(peer.id(), peer);
                    }
                }
                SessionBlob::from_session_data(&data)?
            };
            self.persist_snapshot(snapshot).await
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, Self::Error>> {
        Box::pin(async move { Ok(self.lock()?.updates_state.clone()) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            let snapshot = {
                let mut data = self.lock()?;
                match update {
                    UpdateState::All(updates_state) => {
                        data.updates_state = updates_state;
                    }
                    UpdateState::Primary { pts, date, seq } => {
                        data.updates_state.pts = pts;
                        data.updates_state.date = date;
                        data.updates_state.seq = seq;
                    }
                    UpdateState::Secondary { qts } => {
                        data.updates_state.qts = qts;
                    }
                    UpdateState::Channel { id, pts } => {
                        data.updates_state
                            .channels
                            .retain(|channel| channel.id != id);
                        data.updates_state
                            .channels
                            .push(grammers_session::types::ChannelState { id, pts });
                    }
                }
                SessionBlob::from_session_data(&data)?
            };
            self.persist_snapshot(snapshot).await
        })
    }
}
