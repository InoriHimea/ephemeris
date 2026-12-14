//! Multi-instance concurrent `SessionManager` (`T1-11`).
//!
//! Enforces same-device mutual exclusion while enabling concurrent sessions across
//! distinct `device_uri`s, manages lazy triple-buffered preview SHM rings, and
//! provides instantaneous global panic-stop freezing.

use core_ipc::{
    format_shm_name, PreviewSubscribeResult, SessionStartParams, SessionState, SessionSummary,
    ShmRingWriter,
};
use ephemeris_plugin_sdk::{AccountProfileId, SessionId};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("device {0} is already locked by an active session")]
    DeviceBusy(String),
    #[error("session {0} not found")]
    NotFound(String),
    #[error("invalid state transition for session {0}")]
    InvalidTransition(String),
    #[error("shared memory initialization failed: {0}")]
    Shm(String),
}

struct ManagedSession {
    session_id: SessionId,
    account_profile_id: AccountProfileId,
    game_id: String,
    device_uri: String,
    state: SessionState,
    is_write_session: bool,
    current_step: String,
    progress_pct: u8,
    started_at_ms: u64,
    preview_ring: Option<ShmRingWriter>,
    cancel_tx: tokio::sync::watch::Sender<bool>,
}

impl ManagedSession {
    fn summary(&self) -> SessionSummary {
        SessionSummary {
            session_id: self.session_id.clone(),
            account_profile_id: self.account_profile_id.clone(),
            game_id: self.game_id.clone(),
            device_uri: self.device_uri.clone(),
            state: self.state,
            is_write_session: self.is_write_session,
            current_step: self.current_step.clone(),
            progress_pct: self.progress_pct,
            preview_subscribers: self
                .preview_ring
                .as_ref()
                .map(|r| r.subscriber_count())
                .unwrap_or(0),
            started_at_ms: self.started_at_ms,
        }
    }

    fn is_active(&self) -> bool {
        matches!(self.state, SessionState::Running | SessionState::Paused)
    }
}

/// Manages all active and recent automation sessions inside `ephemerisd`.
pub struct SessionManager {
    sessions: HashMap<SessionId, ManagedSession>,
    default_preview_width: u32,
    default_preview_height: u32,
}

impl SessionManager {
    pub fn new(default_preview_width: u32, default_preview_height: u32) -> Self {
        Self {
            sessions: HashMap::new(),
            default_preview_width,
            default_preview_height,
        }
    }

    /// Starts a new session, rejecting concurrent ownership of the same `device_uri`.
    pub fn start_session(
        &mut self,
        params: SessionStartParams,
    ) -> Result<SessionSummary, SessionError> {
        let already_in_use = self
            .sessions
            .values()
            .any(|s| s.is_active() && s.device_uri == params.device_uri);
        if already_in_use {
            return Err(SessionError::DeviceBusy(params.device_uri));
        }

        let session_id = SessionId::new(Uuid::now_v7().to_string());
        let first_step = params
            .task_chain
            .first()
            .map(|t| format!("queued:{}", t.plugin_id))
            .unwrap_or_else(|| "idle:attached".to_owned());

        let (cancel_tx, _) = tokio::sync::watch::channel(false);
        let managed = ManagedSession {
            session_id: session_id.clone(),
            account_profile_id: params.account_profile_id,
            game_id: params.game_id,
            device_uri: params.device_uri,
            state: SessionState::Running,
            is_write_session: params.is_write_session,
            current_step: first_step,
            progress_pct: 0,
            started_at_ms: now_epoch_ms(),
            preview_ring: None,
            cancel_tx,
        };
        let summary = managed.summary();
        self.sessions.insert(session_id, managed);
        Ok(summary)
    }

    /// Returns a cancellation receiver for a live background session worker.
    pub fn subscribe_cancel(&self, id: &SessionId) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.sessions.get(id).map(|s| s.cancel_tx.subscribe())
    }

    /// Updates a running session's step label & progress percentage (ignored if already stopped/panic-stopped).
    pub fn update_progress(
        &mut self,
        id: &SessionId,
        step: impl Into<String>,
        progress_pct: u8,
    ) -> Option<SessionSummary> {
        let session = self.sessions.get_mut(id)?;
        if !session.is_active() {
            return None;
        }
        session.current_step = step.into();
        session.progress_pct = progress_pct.min(100);
        Some(session.summary())
    }

    pub fn pause_session(&mut self, id: &SessionId) -> Result<SessionSummary, SessionError> {
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_string()))?;
        if session.state != SessionState::Running {
            return Err(SessionError::InvalidTransition(id.to_string()));
        }
        session.state = SessionState::Paused;
        Ok(session.summary())
    }

    pub fn resume_session(&mut self, id: &SessionId) -> Result<SessionSummary, SessionError> {
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_string()))?;
        if session.state != SessionState::Paused {
            return Err(SessionError::InvalidTransition(id.to_string()));
        }
        session.state = SessionState::Running;
        Ok(session.summary())
    }

    pub fn stop_session(&mut self, id: &SessionId) -> Result<SessionSummary, SessionError> {
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_string()))?;
        let _ = session.cancel_tx.send(true);
        session.state = SessionState::Stopped;
        session.preview_ring = None;
        Ok(session.summary())
    }

    /// Marks an active session as cleanly completed (`100%`), releasing its device lock immediately.
    pub fn complete_session(
        &mut self,
        id: &SessionId,
        step: impl Into<String>,
    ) -> Option<SessionSummary> {
        let session = self.sessions.get_mut(id)?;
        if !session.is_active() {
            return None;
        }
        session.state = SessionState::Completed;
        session.current_step = step.into();
        session.progress_pct = 100;
        session.preview_ring = None;
        Some(session.summary())
    }

    /// Marks an active session as failed, recording the error step and releasing its device lock.
    pub fn fail_session(
        &mut self,
        id: &SessionId,
        step: impl Into<String>,
    ) -> Option<SessionSummary> {
        let session = self.sessions.get_mut(id)?;
        if !session.is_active() {
            return None;
        }
        session.state = SessionState::Failed;
        session.current_step = step.into();
        session.preview_ring = None;
        Some(session.summary())
    }

    /// Freezes and stops every active session immediately (bound to `F12` global panic stop).
    pub fn panic_stop_all(&mut self, reason: &str) -> Vec<SessionId> {
        let mut affected = Vec::new();
        for session in self.sessions.values_mut() {
            if session.is_active() {
                let _ = session.cancel_tx.send(true);
                session.state = SessionState::PanicStopped;
                session.current_step = format!("panic_stop:{reason}");
                session.preview_ring = None;
                affected.push(session.session_id.clone());
            }
        }
        affected
    }

    pub fn list_sessions(&self) -> Vec<SessionSummary> {
        let mut list: Vec<SessionSummary> = self.sessions.values().map(|s| s.summary()).collect();
        list.sort_by_key(|s| s.started_at_ms);
        list
    }

    /// Returns `true` if any active session is flagged as holding write/destructive operations.
    pub fn has_active_write_session(&self) -> bool {
        self.sessions
            .values()
            .any(|s| s.is_active() && s.is_write_session)
    }

    /// Lazily initializes (if needed) and subscribes a preview consumer to a session's SHM ring.
    pub fn preview_subscribe(
        &mut self,
        id: &SessionId,
    ) -> Result<PreviewSubscribeResult, SessionError> {
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_string()))?;

        if session.preview_ring.is_none() {
            let shm_name = format_shm_name(id.as_str());
            let writer = ShmRingWriter::create(
                shm_name,
                self.default_preview_width,
                self.default_preview_height,
            )
            .map_err(|e| SessionError::Shm(e.to_string()))?;
            session.preview_ring = Some(writer);
        }

        let writer = session
            .preview_ring
            .as_ref()
            .expect("ring just initialized");
        writer.add_subscriber();
        let info = writer.info();
        Ok(PreviewSubscribeResult {
            shm_name: info.shm_name,
            width: info.width,
            height: info.height,
            slot_count: info.slot_count,
            stride: info.stride,
        })
    }

    /// Decrements preview subscriber count; drops the SHM ring when count reaches zero.
    pub fn preview_unsubscribe(&mut self, id: &SessionId) -> Result<usize, SessionError> {
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_string()))?;
        let remaining = match session.preview_ring.as_ref() {
            Some(writer) => writer.remove_subscriber(),
            None => 0,
        };
        if remaining == 0 {
            session.preview_ring = None;
        }
        Ok(remaining)
    }

    /// Detaches preview subscriptions across all sessions (called when GUI detaches to background).
    pub fn preview_unsubscribe_all(&mut self) -> usize {
        let mut detached = 0usize;
        for session in self.sessions.values_mut() {
            if session.preview_ring.take().is_some() {
                detached += 1;
            }
        }
        detached
    }

    /// Writes a frame into the session's SHM ring only when subscribed (zero-copy when idle).
    pub fn publish_preview_frame(
        &mut self,
        id: &SessionId,
        rgba: &[u8],
    ) -> Result<Option<(u32, u64)>, SessionError> {
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_string()))?;
        let Some(writer) = session.preview_ring.as_mut() else {
            return Ok(None);
        };
        writer
            .write_frame_if_subscribed(rgba)
            .map_err(|e| SessionError::Shm(e.to_string()))
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
