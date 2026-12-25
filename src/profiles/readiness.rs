//! Whether new conversations open with an agent that can ask its model, and
//! what the person has to connect when they do not.
use super::*;

impl Profiles {
    /// What the person has to connect before agent `id` can ask its model: a
    /// first agent, or the credential of the agent's connection. The provider
    /// is not contacted, so a key it would refuse is not reported.
    pub(crate) async fn missing_sign_in(&self, id: &ChannelId) -> Option<String> {
        let state = self.state.lock().await;
        let Some(agent) = state.store.agent(id.as_str()) else {
            // Another agent can be selected: that one is gone, not signed out.
            return state.store.selected().is_none().then(no_agent);
        };
        let connection = state.store.provider(&agent.provider)?;
        let credential = match &connection.authentication {
            Authentication::ChatGpt { account } => self.accounts.token_source(account).map(drop),
            Authentication::Google { account, .. } => {
                self.accounts.google_token_source(account).map(drop)
            }
            key => key.key().map(drop),
        };
        credential.err()
    }

    /// Whether the next launch opens with an agent that runs, else why not.
    /// The agent is assembled as that launch would, and not installed.
    pub(crate) async fn ready(&self) -> Result<(), String> {
        let state = self.state.lock().await;
        let agent = state
            .store
            .selected()
            .and_then(|id| state.store.agent(&id))
            .ok_or_else(no_agent)?;
        let connection = state
            .store
            .provider(&agent.provider)
            .ok_or("Agent references an unknown provider")?;
        self.assemble(&agent, connection).await.map(drop)
    }
}

fn no_agent() -> String {
    "No agent is set up yet: connect a provider and choose a model".into()
}
