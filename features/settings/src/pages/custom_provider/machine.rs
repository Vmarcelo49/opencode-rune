//! The custom provider dialog's state machine. While it is open the form is being edited, asking
//! whether to discard edits, or saving; fetching the endpoint's models runs beside those, so the
//! form stays editable while a list loads.

use opencode_kit::provider_api::{ListedModel, ProviderApi};
use opencode_kit::servers::ServerKey;
use rune::machine::{Attempt, Effects, Seq};
use serde_json::Value;

use super::draft::{Draft, Problem};

#[derive(Default)]
pub enum State {
    #[default]
    Closed,
    Open(Box<Form>),
}

pub struct Form {
    /// The server the provider is saved on: Settings' selected one when the dialog opened.
    pub server: ServerKey,
    pub draft: Draft,
    /// The form's values when it opened, to tell whether Cancel would lose anything.
    opened: Vec<Vec<String>>,
    /// IDs a new provider can't take: every provider the server has.
    taken: Vec<String>,
    pub phase: Phase,
    pub fetch: Fetch,
    /// Whether the API key field shows what was typed.
    pub key_shown: bool,
    /// The model row showing all its fields; the others show only their ID and name.
    pub expanded: Option<u32>,
}

pub enum Phase {
    Editing { problem: Option<Problem> },
    ConfirmingDiscard,
    Saving { attempt: Attempt },
}

pub enum Fetch {
    Idle,
    Running { attempt: Attempt },
    /// The last fetch worked and added `added` models the form didn't have.
    Done { added: usize },
    Failed(String),
}

pub enum Event {
    Open { server: ServerKey, draft: Box<Draft>, taken: Vec<String> },
    /// A field was typed in or picked: the last problem no longer applies.
    Edited,
    KeyShownToggled,
    /// A model row's header was pressed: it opens, and the open one closes.
    ModelToggled { row: u32 },
    AddModelPressed,
    RemoveModelPressed { row: u32 },
    FetchPressed,
    Fetched { attempt: Attempt, result: Result<Vec<ListedModel>, String> },
    ApplyPressed,
    Saved { attempt: Attempt, result: Result<(), String> },
    /// Cancel, the close button, Escape or a press outside the dialog.
    CancelPressed,
    DiscardConfirmed,
}

pub enum Effect {
    Opened,
    Fetch { attempt: Attempt, server: ServerKey, api: ProviderApi, base_url: String, key: String },
    Save { attempt: Attempt, server: ServerKey, id: String, entry: Value, key: String },
    /// The dialog closed; `saved` names the provider when Apply saved it.
    Closed { saved: Option<String> },
}

pub fn step(seq: &mut Seq, state: &mut State, event: Event) -> Effects<Effect> {
    match (std::mem::take(state), event) {
        (State::Closed, Event::Open { server, draft, taken }) => {
            let opened = draft.values();
            let phase = Phase::Editing { problem: None };
            *state = State::Open(Box::new(Form { server, draft: *draft, opened, taken, phase, fetch: Fetch::Idle, key_shown: false, expanded: None }));
            Effects::one(Effect::Opened)
        }
        (State::Closed, _) => Effects::none(),
        (State::Open(mut form), event) => match step_open(seq, &mut form, event) {
            Outcome::Stay(effect) => {
                *state = State::Open(form);
                effect.map_or_else(Effects::none, Effects::one)
            }
            Outcome::Close { saved } => Effects::one(Effect::Closed { saved }),
        },
    }
}

/// What an event does to an open form: it stays open, asking for at most one effect, or it closes.
enum Outcome {
    Stay(Option<Effect>),
    Close { saved: Option<String> },
}

fn stay() -> Outcome {
    Outcome::Stay(None)
}

fn step_open(seq: &mut Seq, form: &mut Form, event: Event) -> Outcome {
    match (&form.phase, event) {
        (_, Event::Open { .. }) => stay(),

        (Phase::Editing { .. }, Event::Edited) => {
            form.phase = Phase::Editing { problem: None };
            stay()
        }
        (_, Event::Edited) => stay(),
        (_, Event::KeyShownToggled) => {
            form.key_shown = !form.key_shown;
            stay()
        }
        (_, Event::ModelToggled { row }) => {
            form.expanded = if form.expanded == Some(row) { None } else { Some(row) };
            stay()
        }
        (Phase::Editing { .. }, Event::AddModelPressed) => {
            form.expanded = Some(form.draft.add_model());
            form.phase = Phase::Editing { problem: None };
            stay()
        }
        (Phase::Editing { .. }, Event::RemoveModelPressed { row }) => {
            form.draft.remove_model(row);
            form.phase = Phase::Editing { problem: None };
            stay()
        }
        (_, Event::AddModelPressed | Event::RemoveModelPressed { .. }) => stay(),

        (_, Event::FetchPressed) if !matches!(form.fetch, Fetch::Running { .. }) => {
            let attempt = seq.next();
            form.fetch = Fetch::Running { attempt };
            Outcome::Stay(Some(Effect::Fetch {
                attempt,
                server: form.server.clone(),
                api: form.draft.api,
                base_url: form.draft.base_url.text.trim().to_owned(),
                key: form.draft.api_key.text.trim().to_owned(),
            }))
        }
        (_, Event::FetchPressed) => stay(),
        (_, Event::Fetched { attempt, result }) => {
            if matches!(form.fetch, Fetch::Running { attempt: running } if running == attempt) {
                form.fetch = match result {
                    Ok(models) => Fetch::Done { added: form.draft.merge_fetched(models) },
                    Err(message) => Fetch::Failed(message),
                };
            }
            stay()
        }

        (Phase::Editing { .. }, Event::ApplyPressed) => match form.draft.validate(&form.taken) {
            Err(problem) => {
                // Open the model the problem is in, so its field shows.
                if let Some(row) = problem.row() {
                    form.expanded = Some(row);
                }
                form.phase = Phase::Editing { problem: Some(problem) };
                stay()
            }
            // Nothing to write: close without a word.
            Ok(()) if !form.draft.changed() => Outcome::Close { saved: None },
            Ok(()) => {
                let attempt = seq.next();
                form.phase = Phase::Saving { attempt };
                Outcome::Stay(Some(Effect::Save {
                    attempt,
                    server: form.server.clone(),
                    id: form.draft.id(),
                    entry: form.draft.to_config(),
                    key: form.draft.api_key.text.trim().to_owned(),
                }))
            }
        },
        (_, Event::ApplyPressed) => stay(),
        (Phase::Saving { attempt: saving }, Event::Saved { attempt, result }) if *saving == attempt => match result {
            Ok(()) => Outcome::Close { saved: Some(form.draft.name.text.trim().to_owned()) },
            Err(message) => {
                form.phase = Phase::Editing { problem: Some(Problem::Server(message)) };
                stay()
            }
        },
        (_, Event::Saved { .. }) => stay(),

        (Phase::Editing { .. }, Event::CancelPressed) if form.draft.values() != form.opened => {
            form.phase = Phase::ConfirmingDiscard;
            stay()
        }
        (Phase::Editing { .. }, Event::CancelPressed) => Outcome::Close { saved: None },
        (Phase::ConfirmingDiscard, Event::CancelPressed) => {
            form.phase = Phase::Editing { problem: None };
            stay()
        }
        (Phase::ConfirmingDiscard, Event::DiscardConfirmed) => Outcome::Close { saved: None },
        // A save already sent can't be called back, so the dialog waits for its answer.
        (Phase::Saving { .. }, Event::CancelPressed) => stay(),
        (_, Event::DiscardConfirmed) => stay(),
    }
}
