//! Settings › Providers › Custom provider (and Edit provider in a custom provider's menu on
//! Models): a dialog that adds a provider at any OpenAI- or Anthropic-compatible endpoint to
//! OpenCode's global config, with its models and their reasoning variants. Rune's own: the
//! official app dropped its custom provider dialog in opencode#35518.
//!
//! Apply writes the provider's entry with `PATCH /api/experimental/config` (`providers.<id>`) and
//! saves the API key the way the Connect dialog does (`connect/key`), in OpenCode's credential
//! store rather than the config file.

mod draft;
mod machine;
mod models_view;
mod view;

use std::collections::HashMap;

use opencode_i18n::t;
use opencode_kit::client::Server;
use opencode_kit::provider_api::{self, ListedModel, ProviderApi};
use opencode_kit::servers::ServerKey;
use rune::Tx;
use rune::machine::{Attempt, Seq};
use serde_json::{Map, Value, json};

use crate::CUSTOM_PROVIDER_OVERLAY_ID;
use crate::host::SettingsHost;
use crate::jobs::{SettingsJob, SettingsRequest};

pub use draft::Problem;
pub use machine::{Event, Fetch, Form, Phase};
pub use view::dialog;

#[derive(Default)]
pub struct State {
    pub dialog: machine::State,
    seq: Seq,
    /// Per server, the providers its global config file defines with one of the form's APIs: the
    /// ones Edit provider can open, as their config entries.
    editable: HashMap<ServerKey, Map<String, Value>>,
}

impl State {
    pub(crate) fn form(&self) -> Option<&Form> {
        match &self.dialog {
            machine::State::Open(form) => Some(form),
            machine::State::Closed => None,
        }
    }

    pub(crate) fn form_mut(&mut self) -> Option<&mut Form> {
        match &mut self.dialog {
            machine::State::Open(form) => Some(form),
            machine::State::Closed => None,
        }
    }

    pub fn blur(&mut self) {
        if let Some(form) = self.form_mut() {
            let draft = &mut form.draft;
            for field in [&mut draft.name, &mut draft.base_url, &mut draft.api_key] {
                field.focused = false;
            }
            for row in &mut draft.models {
                for field in [&mut row.id, &mut row.name, &mut row.max_input, &mut row.max_output] {
                    field.focused = false;
                }
                for variant in &mut row.variants {
                    variant.value.focused = false;
                }
            }
        }
    }
}

/// Off-thread work for the dialog, run by [`execute`].
#[derive(Clone, Debug)]
pub enum Request {
    LoadEditable { server: ServerKey },
    Fetch { attempt: Attempt, api: ProviderApi, base_url: String, key: String },
    Save { attempt: Attempt, id: String, entry: Value, key: String },
}

/// What a [`Request`] came to, applied by [`apply`].
#[derive(Clone, Debug)]
pub enum Reply {
    EditableLoaded { server: ServerKey, providers: Option<Map<String, Value>> },
    Fetched { attempt: Attempt, result: Result<Vec<ListedModel>, String> },
    Saved { attempt: Attempt, result: Result<(), String> },
}

/// Whether provider `id` on Settings' selected server can be opened in the dialog.
pub fn editable(s: &dyn SettingsHost, id: &str) -> bool {
    s.settings_pages().custom_provider.editable.get(&s.settings_pages().server.key).is_some_and(|providers| providers.contains_key(id))
}

/// Reads which providers the selected server's global config defines, for Edit provider.
pub fn load(s: &mut dyn SettingsHost) {
    let server = s.settings_pages().server.key.clone();
    s.spawn_job(SettingsJob::ForServer { server: server.clone(), request: SettingsRequest::CustomProvider(Request::LoadEditable { server }) });
}

pub fn open_add(s: &mut dyn SettingsHost, tx: &mut Tx) {
    open(s, draft::Draft::new(), tx);
}

pub fn open_edit(s: &mut dyn SettingsHost, id: &str, tx: &mut Tx) {
    let server = s.settings_pages().server.key.clone();
    let entry = s.settings_pages().custom_provider.editable.get(&server).and_then(|providers| providers.get(id));
    if let Some(draft) = entry.and_then(|entry| draft::Draft::from_config(id, entry)) {
        open(s, draft, tx);
    }
}

fn open(s: &mut dyn SettingsHost, draft: draft::Draft, tx: &mut Tx) {
    if !s.can_write() {
        s.toast_fail(t!("common.requestFailed").into(), t!("rune.jobs.readOnly").into());
        return;
    }
    let server = s.settings_pages().server.key.clone();
    // A new provider can't take an ID the server already has: a catalog provider's or one in config.
    let mut taken: Vec<String> = s.integrations(None).unwrap_or_default().iter().map(|i| i.id.clone()).collect();
    taken.extend(s.provider_rows(None).into_iter().map(|row| row.id));
    taken.extend(s.settings_pages().custom_provider.editable.get(&server).into_iter().flat_map(|providers| providers.keys().cloned()));
    dispatch(s, Event::Open { server, draft: Box::new(draft), taken }, tx);
    tx.focus_when_shown("custom-provider-name", tx.focus_visible());
}

/// Steps the dialog's machine and carries out what it asks for.
pub fn dispatch(s: &mut dyn SettingsHost, event: Event, tx: &mut Tx) {
    tx.instant();
    let state = &mut s.settings_pages_mut().custom_provider;
    let effects = machine::step(&mut state.seq, &mut state.dialog, event);
    for effect in effects {
        match effect {
            machine::Effect::Opened => s.on_overlay_opened(CUSTOM_PROVIDER_OVERLAY_ID, tx.focused().map(str::to_owned)),
            machine::Effect::Fetch { attempt, server, api, base_url, key } => {
                s.spawn_job(SettingsJob::ForServer { server, request: SettingsRequest::CustomProvider(Request::Fetch { attempt, api, base_url, key }) });
            }
            machine::Effect::Save { attempt, server, id, entry, key } => {
                s.spawn_job(SettingsJob::ForServer { server, request: SettingsRequest::CustomProvider(Request::Save { attempt, id, entry, key }) });
            }
            machine::Effect::Closed { saved } => {
                s.on_overlay_closed(CUSTOM_PROVIDER_OVERLAY_ID);
                if let Some(name) = saved {
                    s.toast_succeed(t!("rune.settings.customProvider.saved").to_owned(), name);
                    s.sync_catalogs(None);
                    load(s);
                }
            }
        }
    }
}

/// Runs `request` off the UI thread against `srv`.
pub fn execute(srv: &Server, request: Request) -> Reply {
    match request {
        Request::LoadEditable { server } => {
            let providers = srv.get("/api/config").ok().map(|entries| editable_providers(&entries));
            Reply::EditableLoaded { server, providers }
        }
        Request::Fetch { attempt, api, base_url, key } => Reply::Fetched { attempt, result: provider_api::list_models(api, &base_url, &key) },
        Request::Save { attempt, id, entry, key } => Reply::Saved { attempt, result: save(srv, &id, &entry, &key) },
    }
}

fn save(srv: &Server, id: &str, entry: &Value, key: &str) -> Result<(), String> {
    srv.write("PATCH", "/api/experimental/config", Some(json!({ "providers": { id: entry } }))).map_err(|e| crate::jobs::format_wire_error(&e))?;
    // A server from before `providers` joined the config patch answers the same and ignores it,
    // so check that the global config now has the entry as sent.
    let saved = srv.get("/api/config").ok().and_then(|entries| editable_providers(&entries).remove(id));
    if saved.as_ref() != Some(entry) {
        return Err(t!("rune.settings.customProvider.unsupported").to_owned());
    }
    if key.is_empty() {
        return Ok(());
    }
    srv.connect_key(id, None, key, None)
}

/// Applies `reply` on the UI thread.
pub fn apply(s: &mut dyn SettingsHost, reply: Reply, tx: &mut Tx) {
    match reply {
        Reply::EditableLoaded { server, providers } => {
            if let Some(providers) = providers {
                tx.instant();
                s.settings_pages_mut().custom_provider.editable.insert(server, providers);
            }
        }
        Reply::Fetched { attempt, result } => dispatch(s, Event::Fetched { attempt, result }, tx),
        Reply::Saved { attempt, result } => dispatch(s, Event::Saved { attempt, result }, tx),
    }
}

/// The providers the global config file defines with one of the form's APIs, from
/// `GET /api/config`'s entries. Global documents come before the first `directory` entry
/// (`extractGlobalAgentModels`, `agent-models.ts`); a later one overrides an earlier one, and one
/// an integration delivers (the Console's) isn't a file the user can edit.
fn editable_providers(entries: &Value) -> Map<String, Value> {
    let entries = entries.as_array().map(Vec::as_slice).unwrap_or_default();
    let end = entries.iter().position(|e| e["type"] == "directory").unwrap_or(entries.len());
    let mut providers = Map::new();
    for entry in entries[..end].iter().filter(|e| e["type"] == "document") {
        let from_file = entry.get("path").is_some() && entry.get("integrationID").is_none();
        for (id, provider) in entry["info"]["providers"].as_object().into_iter().flatten() {
            let editable = from_file && provider["package"].as_str().and_then(ProviderApi::from_package).is_some();
            if editable {
                providers.insert(id.clone(), provider.clone());
            } else {
                providers.remove(id);
            }
        }
    }
    providers
}
