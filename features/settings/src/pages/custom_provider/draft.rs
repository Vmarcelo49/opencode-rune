//! The custom provider form's contents, and how they read from and write to the provider's entry
//! in OpenCode's config (`providers.<id>`, `packages/schema/src/config/provider.ts`).
//!
//! The form shows only some of an entry's fields. Writing starts from the entry as the config had
//! it and sets only those, so anything else written by hand (headers, costs, a variant's own body,
//! other settings) is kept.

use opencode_kit::provider_api::{ListedModel, ProviderApi};
use rune::TextEdit;
use serde_json::{Map, Value, json};

/// The reasoning-effort labels a variant can have, shown in OpenCode's model picker. Picking one
/// fills in the same word as the value sent to the API: these are the effort values OpenCode's own
/// variants send (`packages/core/src/variant.ts`), and the user can type another.
pub const EFFORTS: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone)]
pub struct Draft {
    /// The provider's ID once it exists; a new provider's comes from its name ([`slug`]).
    pub existing_id: Option<String>,
    pub name: TextEdit,
    pub base_url: TextEdit,
    /// Empty keeps the key already saved for the provider, if any.
    pub api_key: TextEdit,
    pub api: ProviderApi,
    pub models: Vec<ModelRow>,
    /// The entry as the config had it (`{}` for a new provider).
    original: Value,
    /// Gives each new row a key the view can find it by after rows above it are removed.
    next_row: u32,
}

#[derive(Clone)]
pub struct ModelRow {
    pub key: u32,
    pub id: TextEdit,
    pub name: TextEdit,
    pub max_input: TextEdit,
    pub max_output: TextEdit,
    pub images: bool,
    pub variants: Vec<VariantRow>,
    original: Value,
}

#[derive(Clone)]
pub struct VariantRow {
    pub label: String,
    pub value: TextEdit,
    original: Value,
}

/// Why Apply can't save the form, and which field to point at.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    NameMissing,
    /// A new provider's ID is already a provider's.
    IdTaken(String),
    BaseUrlInvalid,
    ModelIdMissing { row: u32 },
    ModelIdRepeated { row: u32, id: String },
    LimitInvalid { row: u32 },
    VariantRepeated { row: u32, label: String },
    /// The server refused the save, in its words.
    Server(String),
}

impl Problem {
    /// The model row the problem is in, if it is in one.
    pub fn row(&self) -> Option<u32> {
        match self {
            Problem::ModelIdMissing { row } | Problem::ModelIdRepeated { row, .. } | Problem::LimitInvalid { row } | Problem::VariantRepeated { row, .. } => Some(*row),
            Problem::NameMissing | Problem::IdTaken(_) | Problem::BaseUrlInvalid | Problem::Server(_) => None,
        }
    }
}

impl Draft {
    pub fn new() -> Draft {
        Draft { existing_id: None, name: TextEdit::new(""), base_url: TextEdit::new(""), api_key: TextEdit::new(""), api: ProviderApi::default(), models: Vec::new(), original: json!({}), next_row: 0 }
    }

    /// The form for provider `id` as `entry` configures it, or None when its package isn't one of
    /// the APIs the form offers.
    pub fn from_config(id: &str, entry: &Value) -> Option<Draft> {
        let api = ProviderApi::from_package(entry["package"].as_str()?)?;
        let mut draft = Draft {
            existing_id: Some(id.to_owned()),
            name: TextEdit::new(entry["name"].as_str().unwrap_or(id)),
            base_url: TextEdit::new(entry["settings"]["baseURL"].as_str().unwrap_or_default()),
            api_key: TextEdit::new(""),
            api,
            models: Vec::new(),
            original: entry.clone(),
            next_row: 0,
        };
        for (model_id, model) in entry["models"].as_object().into_iter().flatten() {
            let key = draft.take_row_key();
            draft.models.push(ModelRow::from_config(key, model_id, model));
        }
        Some(draft)
    }

    /// An existing provider's name as the config has it, which the dialog's title keeps while the
    /// name field is edited.
    pub fn saved_name(&self) -> Option<&str> {
        let id = self.existing_id.as_deref()?;
        Some(self.original["name"].as_str().unwrap_or(id))
    }

    /// The provider's ID: the existing one, else one made from the name.
    pub fn id(&self) -> String {
        self.existing_id.clone().unwrap_or_else(|| slug(&self.name.text))
    }

    pub fn add_model(&mut self) -> u32 {
        let key = self.take_row_key();
        self.models.push(ModelRow::new(key, "", None));
        key
    }

    pub fn remove_model(&mut self, key: u32) {
        self.models.retain(|row| row.key != key);
    }

    pub fn model_mut(&mut self, key: u32) -> Option<&mut ModelRow> {
        self.models.iter_mut().find(|row| row.key == key)
    }

    /// Adds the fetched models the form doesn't have yet, by ID. Rows already there, fetched before
    /// or typed in, are left as they are. Returns how many were added.
    pub fn merge_fetched(&mut self, fetched: Vec<ListedModel>) -> usize {
        let mut added = 0;
        for model in fetched {
            if self.models.iter().any(|row| row.id.text.trim() == model.id) {
                continue;
            }
            let key = self.take_row_key();
            self.models.push(ModelRow::new(key, &model.id, Some(&model)));
            added += 1;
        }
        added
    }

    /// Checks what Apply needs: a name, an `http(s)` base URL, and per model an ID no other model
    /// has, whole-number limits and no variant label twice. `taken` are the IDs of the providers
    /// there already, which a new provider's ID mustn't be.
    pub fn validate(&self, taken: &[String]) -> Result<(), Problem> {
        if self.name.text.trim().is_empty() || self.id().is_empty() {
            return Err(Problem::NameMissing);
        }
        if self.existing_id.is_none() && taken.contains(&self.id()) {
            return Err(Problem::IdTaken(self.id()));
        }
        let url = self.base_url.text.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() <= "https://".len() {
            return Err(Problem::BaseUrlInvalid);
        }
        for (at, row) in self.models.iter().enumerate() {
            let id = row.id.text.trim();
            if id.is_empty() {
                return Err(Problem::ModelIdMissing { row: row.key });
            }
            if self.models[..at].iter().any(|earlier| earlier.id.text.trim() == id) {
                return Err(Problem::ModelIdRepeated { row: row.key, id: id.to_owned() });
            }
            if limit(&row.max_input).is_err() || limit(&row.max_output).is_err() {
                return Err(Problem::LimitInvalid { row: row.key });
            }
            for (v, variant) in row.variants.iter().enumerate() {
                if row.variants[..v].iter().any(|earlier| earlier.label == variant.label) {
                    return Err(Problem::VariantRepeated { row: row.key, label: variant.label.clone() });
                }
            }
        }
        Ok(())
    }

    /// The provider's config entry as the form has it. Call after [`Draft::validate`].
    pub fn to_config(&self) -> Value {
        let mut entry = as_object(&self.original);
        entry.insert("name".into(), self.name.text.trim().into());
        entry.insert("package".into(), self.api.package().into());
        let mut settings = as_object(&self.original["settings"]);
        settings.insert("baseURL".into(), self.base_url.text.trim().into());
        entry.insert("settings".into(), settings.into());
        let models: Map<String, Value> = self.models.iter().map(|row| (row.id.text.trim().to_owned(), row.to_config())).collect();
        set_or_remove(&mut entry, "models", (!models.is_empty() || self.original.get("models").is_some()).then(|| models.into()));
        entry.into()
    }

    /// Whether Apply would write something: the entry differs from the config's, or a key was typed.
    pub fn changed(&self) -> bool {
        self.existing_id.is_none() || self.to_config() != self.original || !self.api_key.text.is_empty()
    }

    /// What the user typed and picked, one list per provider and per model, to tell whether the
    /// form was touched since it opened.
    pub fn values(&self) -> Vec<Vec<String>> {
        let provider = vec![self.name.text.clone(), self.base_url.text.clone(), self.api_key.text.clone(), self.api.package().to_owned()];
        let models = self.models.iter().map(|row| {
            let mut values = vec![row.id.text.clone(), row.name.text.clone(), row.max_input.text.clone(), row.max_output.text.clone(), row.images.to_string()];
            values.extend(row.variants.iter().flat_map(|v| [v.label.clone(), v.value.text.clone()]));
            values
        });
        std::iter::once(provider).chain(models).collect()
    }

    fn take_row_key(&mut self) -> u32 {
        self.next_row += 1;
        self.next_row
    }
}

impl ModelRow {
    /// A row for model `id`, filled from what the endpoint listed when it was fetched. A model takes
    /// images unless the endpoint says it doesn't or it's unticked, as OpenCode assumes when its
    /// config doesn't say (`Model.Capabilities.default`, `packages/schema/src/model.ts`).
    fn new(key: u32, id: &str, listed: Option<&ListedModel>) -> ModelRow {
        let number = |n: Option<u64>| TextEdit::new(n.map(|n| n.to_string()).unwrap_or_default());
        ModelRow {
            key,
            id: TextEdit::new(id),
            name: TextEdit::new(listed.and_then(|m| m.name.as_deref()).unwrap_or(id)),
            max_input: number(listed.and_then(|m| m.context)),
            max_output: number(listed.and_then(|m| m.output)),
            images: listed.and_then(|m| m.images).unwrap_or(true),
            variants: Vec::new(),
            original: json!({}),
        }
    }

    fn from_config(key: u32, id: &str, model: &Value) -> ModelRow {
        let number = |n: &Value| TextEdit::new(n.as_u64().map(|n| n.to_string()).unwrap_or_default());
        ModelRow {
            key,
            id: TextEdit::new(id),
            name: TextEdit::new(model["name"].as_str().unwrap_or(id)),
            max_input: number(&model["limit"]["context"]),
            max_output: number(&model["limit"]["output"]),
            images: inputs(model).iter().any(|input| input == "image"),
            variants: model["variants"].as_array().into_iter().flatten().map(VariantRow::from_config).collect(),
            original: model.clone(),
        }
    }

    pub fn add_variant(&mut self) {
        // The first label the model doesn't have yet.
        let label = EFFORTS.into_iter().find(|effort| !self.variants.iter().any(|v| v.label == *effort)).unwrap_or(EFFORTS[0]);
        self.variants.push(VariantRow { label: label.to_owned(), value: TextEdit::new(label), original: json!({}) });
    }

    /// Picks `label` for variant `at`. Its value follows the label unless the user typed their own.
    pub fn remove_variant(&mut self, at: usize) {
        if at < self.variants.len() {
            self.variants.remove(at);
        }
    }

    pub fn pick_label(&mut self, at: usize, label: &str) {
        let Some(variant) = self.variants.get_mut(at) else { return };
        if variant.value.text.is_empty() || variant.value.text == variant.label {
            variant.value = TextEdit::new(label);
        }
        variant.label = label.to_owned();
    }

    /// "Max input tokens" is the model's context window (`limit.context`), which OpenCode compacts
    /// and meters against. Inputs and variants are written only when they say something the entry
    /// didn't already mean, so opening and applying an untouched model writes nothing new.
    fn to_config(&self) -> Value {
        let mut model = as_object(&self.original);
        // OpenCode shows the ID when a model has no name, so a name that is just the ID isn't written.
        let name = self.name.text.trim();
        let named = !name.is_empty() && (name != self.id.text.trim() || self.original.get("name").is_some());
        set_or_remove(&mut model, "name", named.then(|| name.into()));
        let mut limits = as_object(&self.original["limit"]);
        set_or_remove(&mut limits, "context", limit(&self.max_input).ok().flatten().map(Value::from));
        set_or_remove(&mut limits, "output", limit(&self.max_output).ok().flatten().map(Value::from));
        set_or_remove(&mut model, "limit", (!limits.is_empty()).then(|| limits.into()));
        let mut input = inputs(&self.original);
        if self.images && !input.iter().any(|i| i == "image") {
            input.push("image".into());
        }
        if !self.images {
            input.retain(|i| i != "image");
        }
        if input != inputs(&self.original) {
            let mut capabilities = as_object(&self.original["capabilities"]);
            capabilities.insert("input".into(), input.into());
            model.insert("capabilities".into(), capabilities.into());
        }
        // Without `capabilities.reasoning` OpenCode makes no variants of its own for a custom model,
        // so it offers exactly these (`packages/core/src/config/plugin/provider.ts`).
        let variants: Vec<Value> = self.variants.iter().map(VariantRow::to_config).collect();
        set_or_remove(&mut model, "variants", (!variants.is_empty() || self.original.get("variants").is_some()).then(|| variants.into()));
        model.into()
    }
}

impl VariantRow {
    fn from_config(variant: &Value) -> VariantRow {
        VariantRow { label: variant["id"].as_str().unwrap_or_default().to_owned(), value: TextEdit::new(effort(variant).unwrap_or_default()), original: variant.clone() }
    }

    /// The variant with its label as `id` and its value as the reasoning effort: OpenCode's
    /// `settings.reasoningEffort`, which each package spells for its API.
    fn to_config(&self) -> Value {
        let mut variant = as_object(&self.original);
        variant.insert("id".into(), self.label.clone().into());
        // A hand-written variant that sends `body.reasoning_effort` keeps sending it there.
        let (holder, key) = if self.original["body"].get("reasoning_effort").is_some() { ("body", "reasoning_effort") } else { ("settings", "reasoningEffort") };
        let value = self.value.text.trim();
        if value.is_empty() && self.original[holder].get(key).is_none() {
            return variant.into();
        }
        let mut fields = as_object(&self.original[holder]);
        set_or_remove(&mut fields, key, (!value.is_empty()).then(|| value.into()));
        set_or_remove(&mut variant, holder, (!fields.is_empty()).then(|| fields.into()));
        variant.into()
    }
}

/// A new provider's ID from its name: lowercase ASCII letters and digits, with a dash for anything
/// else, starting with a letter (as `Provider ID` in OpenCode's config must).
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    match out.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => out.to_owned(),
        Some(_) => format!("custom-{out}"),
        None => String::new(),
    }
}

/// A token limit field: empty for none, else a whole number.
fn limit(field: &TextEdit) -> Result<Option<u64>, ()> {
    let text = field.text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<u64>().map(Some).map_err(|_| ())
}

/// The inputs a model entry takes; OpenCode's default, text and images, when it doesn't say.
fn inputs(model: &Value) -> Vec<String> {
    match model["capabilities"]["input"].as_array() {
        Some(list) => list.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        None => vec!["text".into(), "image".into()],
    }
}

/// A variant's reasoning effort, wherever it sends it.
fn effort(variant: &Value) -> Option<&str> {
    variant["settings"]["reasoningEffort"].as_str().or_else(|| variant["body"]["reasoning_effort"].as_str())
}

fn as_object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn set_or_remove(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            map.insert(key.to_owned(), value);
        }
        None => {
            map.remove(key);
        }
    }
}
