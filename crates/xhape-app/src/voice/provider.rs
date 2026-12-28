use super::*;

const USER: &str = "elevenlabs-api-key";

pub(super) fn entry() -> Result<keyring::v1::Entry> {
    keyring::v1::Entry::new("Xhape", USER).map_err(|_| Error::SecureStore)
}

pub(super) fn key(state: &VoiceState) -> Result<String> {
    if let Some(key) = state
        .key
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return Ok(key);
    }
    let entry = entry()?;
    match entry.get_password() {
        Ok(key) => Ok(key),
        Err(keyring::v1::Error::NoEntry) => Err(Error::MissingKey),
        Err(_) => Err(Error::SecureStore),
    }
}

impl App {
    /// The key of the message that says whether there is a provider key and where it is kept. It may ask the
    /// system's secure store, which can take a while.
    pub fn voice_key_status(&self) -> String {
        let session_only = *self
            .voice
            .session_only
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match key(&self.voice) {
            Ok(_) if session_only => "voice.keySession".into(),
            Ok(_) => "voice.keySaved".into(),
            Err(Error::MissingKey) => "voice.keyMissing".into(),
            Err(err) => err.message_key(),
        }
    }

    /// Keeps the provider key in the system's secure store, or only for this session.
    pub fn voice_key_set(&self, api_key: String, session_only: bool) -> Result<()> {
        let state = &self.voice;
        if api_key.trim().is_empty() || api_key.len() > 1024 || api_key.contains(['\r', '\n']) {
            return Err(Error::InvalidInput);
        }
        if !session_only {
            entry()?
                .set_password(api_key.trim())
                .map_err(|_| Error::SecureStore)?;
        }
        state
            .voices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        *state.key.lock().unwrap_or_else(PoisonError::into_inner) = Some(api_key.trim().into());
        *state
            .session_only
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = session_only;
        Ok(())
    }

    pub fn voice_key_delete(&self) -> Result<()> {
        let state = &self.voice;
        state
            .voices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        *state.key.lock().unwrap_or_else(PoisonError::into_inner) = None;
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::v1::Error::NoEntry) => {}
            Err(_) => return Err(Error::SecureStore),
        }
        state
            .voices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        *state.key.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *state
            .session_only
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = false;
        Ok(())
    }

    /// The voices the provider offers, remembering their names for the jobs.
    pub fn voice_list(&self) -> Result<Vec<xhape_voice::Voice>> {
        let api_key = key(&self.voice)?;
        let voices = xhape_voice::SpeechClient::new()
            .and_then(|client| client.voices(&api_key))
            .map_err(|error| Error::Provider { error })?;
        *self
            .voice
            .voices
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = voices
            .iter()
            .map(|v| (v.voice_id.clone(), v.name.clone()))
            .collect();
        Ok(voices)
    }
}
