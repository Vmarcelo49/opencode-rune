//! The custom provider dialog: the provider's fields over its models (`models_view`), with
//! Cancel and Apply below, and the Discard changes? confirmation over it while it asks.

use opencode_i18n::t;
use opencode_kit::provider_api::ProviderApi;
use opencode_ui::focus::FocusExt as _;
use opencode_ui::palette::{Elevate as _, Pal, kit};
use opencode_ui::popup::PopupHost;
use opencode_ui::scroller::scroller;
use opencode_ui::widgets::{self, DialogSize, Fit, dialog_window, sized_modal};
use rune::{Cx, El, TextEdit, TextStyle, Tx, col, icon, row, spacer, text};
use rune_kit::{ButtonVariant, TextInput};
use rune_theme_opencode::icons as ic;

use super::draft::{Draft, Problem};
use super::machine::{Event, Fetch, Form, Phase};
use super::{dispatch, models_view};
use crate::host::SettingsHost;
use crate::pages::NAME;

/// `dialog-title`: 15 on 20 at 530, -0.13 tracking.
const TITLE: TextStyle = TextStyle::new(15.0, 530.0).lh(20.0).tracking(-0.13);

/// The dialog while it is open, and the discard confirmation over it while that asks.
pub fn dialog<H: SettingsHost + PopupHost + 'static>(s: &H, p: &Pal, cx: &Cx<H>) -> Vec<El> {
    let Some(form) = s.settings_pages().custom_provider.form() else { return Vec::new() };
    let win = dialog_window(cx, s.zoom());
    let title = match form.draft.saved_name() {
        Some(name) => t!("rune.settings.customProvider.edit.title", provider = name),
        None => t!("rune.settings.customProvider.add").to_owned(),
    };
    let body = col()
        .key("custom-provider-body")
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(24.0)
        .child(provider_fields(s, p, form))
        .child(models_view::section(s, p, form));
    let scroll = scroller("custom-provider-scroll").build::<H>(p, col().w_full().grow(1.0).shrink().min_h(0.0), body);
    let card = col()
        .key("custom-provider-card")
        .role("dialog")
        .label(title.clone())
        .radius(12.0)
        .fill(p.layer1)
        .elevate(p.overlay)
        .modal_tx(true, |s: &mut H, tx: &mut Tx| dispatch(s, Event::CancelPressed, tx))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .clip_rounded(12.0)
                .child(
                    row()
                        .key("custom-provider-header")
                        .w_full()
                        .padding(16.0)
                        .items_start()
                        .child(text(title).font(TITLE).color(p.text).wrap().grow(1.0).shrink().min_w(0.0))
                        .child(crate::dialog_close_button::<H>(p, "custom-provider-close", |s: &mut H, tx: &mut Tx| dispatch(s, Event::CancelPressed, tx))),
                )
                .child(scroll)
                .child(footer::<H>(p, form)),
        );
    let mut layers = sized_modal("custom-provider", p, DialogSize::Large, Fit::Fixed, win, card);
    if matches!(form.phase, Phase::ConfirmingDiscard) {
        layers.extend(discard_confirmation::<H>(p, win));
    }
    layers
}

fn provider_fields<H: SettingsHost + PopupHost + 'static>(s: &H, p: &Pal, form: &Form) -> El {
    let draft = &form.draft;
    let busy = matches!(form.phase, Phase::Saving { .. });
    let problem = problem(form);
    let k = &kit(p);
    let name = input::<H>(&draft.name, t!("rune.settings.customProvider.name"), t!("rune.settings.customProvider.name.placeholder"), busy, |form| Some(&mut form.draft.name))
        .invalid(matches!(problem, Some(Problem::NameMissing | Problem::IdTaken(_))))
        .build(k)
        .key("custom-provider-name");
    let base_url = input::<H>(&draft.base_url, t!("rune.settings.customProvider.baseUrl"), "https://api.example.com/v1", busy, |form| Some(&mut form.draft.base_url))
        .invalid(matches!(problem, Some(Problem::BaseUrlInvalid)))
        .build(k)
        .key("custom-provider-base-url");
    // Editing keeps the saved key unless a new one is typed: the server never sends a key back.
    let key_placeholder = if draft.existing_id.is_some() { t!("rune.settings.customProvider.apiKey.keep") } else { "" };
    let (eye, eye_label) = if form.key_shown {
        (&ic::OUTLINE_EYE_SLASH, t!("settings.secrets.action.hideValue"))
    } else {
        (&ic::OUTLINE_EYE, t!("settings.secrets.action.showValue"))
    };
    let key = input::<H>(&draft.api_key, t!("rune.settings.customProvider.apiKey"), key_placeholder, busy, |form| Some(&mut form.draft.api_key))
        .secure()
        .revealed(form.key_shown)
        .trailing(icon_button::<H>(p, "custom-provider-key-eye", eye, eye_label, |s, tx| dispatch(s, Event::KeyShownToggled, tx)));
    let apis = ProviderApi::ALL.iter().map(|api| (api.package().to_owned(), api_name(*api).to_owned())).collect();
    let api = crate::pages::select_cb(s, p, "custom-provider-api", t!("rune.settings.customProvider.api"), apis, draft.api.package(), |s, package, tx| {
        edit_draft(s, tx, |draft| draft.api = ProviderApi::from_package(package).unwrap_or_default())
    });
    col()
        .key("custom-provider-fields")
        .w_full()
        .gap(16.0)
        .child(labeled(p, t!("rune.settings.customProvider.name"), name))
        .child(labeled(p, t!("rune.settings.customProvider.baseUrl"), base_url))
        .child(labeled(p, t!("rune.settings.customProvider.apiKey"), key.build(k).key("custom-provider-key")))
        .child(labeled(p, t!("rune.settings.customProvider.api"), row().child(api)))
}

fn footer<H: SettingsHost + 'static>(p: &Pal, form: &Form) -> El {
    let saving = matches!(form.phase, Phase::Saving { .. });
    let k = &kit(p);
    let cancel = widgets::button(t!("common.cancel"), ButtonVariant::Ghost)
        .disabled(saving)
        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::CancelPressed, tx))
        .build(k)
        .key("custom-provider-cancel");
    // The machine ignores a second press while it saves.
    let apply = widgets::button(t!("rune.settings.customProvider.apply"), if saving { ButtonVariant::Loading } else { ButtonVariant::Contrast })
        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::ApplyPressed, tx))
        .build(k)
        .key("custom-provider-apply");
    let message = problem(form).map(|problem| text(problem_text(problem)).font(widgets::BODY).color(p.danger).wrap().shrink().min_w(0.0));
    row()
        .key("custom-provider-footer")
        .w_full()
        .padding(16.0)
        .gap(8.0)
        .center_y()
        .children(message)
        .child(spacer())
        .child(cancel)
        .child(apply)
}

/// "Discard changes?" over the dialog, asked when Cancel would lose edits.
fn discard_confirmation<H: SettingsHost + 'static>(p: &Pal, win: [f32; 2]) -> Vec<El> {
    let k = &kit(p);
    let keep = widgets::button(t!("rune.settings.customProvider.discard.keep"), ButtonVariant::Neutral)
        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::CancelPressed, tx))
        .build(k)
        .key("custom-provider-discard-keep")
        .autofocus();
    let discard = widgets::button(t!("rune.settings.customProvider.discard.confirm"), ButtonVariant::Danger)
        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::DiscardConfirmed, tx))
        .build(k)
        .key("custom-provider-discard-confirm");
    let title = t!("rune.settings.customProvider.discard.title");
    let card = col()
        .key("custom-provider-discard-card")
        .role("alertdialog")
        .label_static(title)
        .radius(12.0)
        .fill(p.layer1)
        .elevate(p.overlay)
        .modal_tx(true, |s: &mut H, tx: &mut Tx| dispatch(s, Event::CancelPressed, tx))
        .child(
            col()
                .w_full()
                .padding(16.0)
                .gap(4.0)
                .child(text(title).font(TITLE).color(p.text))
                .child(text(t!("rune.settings.customProvider.discard.description")).font(widgets::BODY).color(p.muted).wrap().w_full()),
        )
        .child(row().w_full().padding(16.0).gap(8.0).child(spacer()).child(keep).child(discard));
    sized_modal("custom-provider-discard", p, DialogSize::Normal, Fit::Content, win, card)
}

/// The problem Apply found, while the form shows it.
pub(super) fn problem(form: &Form) -> Option<&Problem> {
    match &form.phase {
        Phase::Editing { problem } => problem.as_ref(),
        Phase::ConfirmingDiscard | Phase::Saving { .. } => None,
    }
}

fn problem_text(problem: &Problem) -> String {
    match problem {
        Problem::NameMissing => t!("rune.settings.customProvider.problem.name").to_owned(),
        Problem::IdTaken(id) => t!("rune.settings.customProvider.problem.idTaken", id = id),
        Problem::BaseUrlInvalid => t!("rune.settings.customProvider.problem.baseUrl").to_owned(),
        Problem::ModelIdMissing { .. } => t!("rune.settings.customProvider.problem.modelId").to_owned(),
        Problem::ModelIdRepeated { id, .. } => t!("rune.settings.customProvider.problem.modelIdRepeated", id = id),
        Problem::LimitInvalid { .. } => t!("rune.settings.customProvider.problem.limit").to_owned(),
        Problem::VariantRepeated { label, .. } => t!("rune.settings.customProvider.problem.variantRepeated", label = label),
        Problem::Server(message) => message.clone(),
    }
}

/// Whether a fetch is under way, for the Fetch models button.
pub(super) fn fetching(form: &Form) -> bool {
    matches!(form.fetch, Fetch::Running { .. })
}

fn api_name(api: ProviderApi) -> &'static str {
    match api {
        ProviderApi::ChatCompletions => t!("rune.settings.customProvider.api.chatCompletions"),
        ProviderApi::Responses => t!("rune.settings.customProvider.api.responses"),
        ProviderApi::Anthropic => t!("rune.settings.customProvider.api.anthropic"),
    }
}

/// Changes the draft. Typing and picking edit the draft directly, as it has no phases of its
/// own; the machine hears of it to drop the problem Apply last found.
pub(super) fn edit_draft(s: &mut dyn SettingsHost, tx: &mut Tx, change: impl FnOnce(&mut Draft)) {
    if let Some(form) = s.settings_pages_mut().custom_provider.form_mut() {
        change(&mut form.draft);
    }
    dispatch(s, Event::Edited, tx);
}

/// A one-line field of the form, editing the `TextEdit` that `field` finds in it.
pub(super) fn input<H: SettingsHost + 'static>(
    edit: &TextEdit,
    label: &str,
    placeholder: &str,
    busy: bool,
    field: impl for<'a> Fn(&'a mut Form) -> Option<&'a mut TextEdit> + 'static,
) -> TextInput {
    TextInput::new(edit)
        .label(label.to_owned())
        .placeholder(placeholder.to_owned())
        .width(None)
        .height(28.0)
        .spellcheck(false)
        .disabled(busy)
        .on_edit_opt(move |s: &mut H| s.settings_pages_mut().custom_provider.form_mut().and_then(&field))
        .on_change(|s: &mut H, tx: &mut Tx| dispatch(s, Event::Edited, tx))
}

/// `label` over `field`.
pub(super) fn labeled(p: &Pal, label: &str, field: El) -> El {
    col().w_full().gap(6.0).child(text(label.to_owned()).font(NAME).color(p.text)).child(field)
}

/// A 24 pt square ghost button with a 14 pt glyph, as Secrets' value field has for its eye.
pub(super) fn icon_button<H: SettingsHost + 'static>(
    p: &Pal,
    key: impl Into<String>,
    glyph: &'static rune::Icon,
    label: &str,
    press: impl Fn(&mut dyn SettingsHost, &mut Tx) + 'static,
) -> El {
    row()
        .key(key.into())
        .role("button")
        .label(label.to_owned())
        .size(24.0, 24.0)
        .center()
        .radius(5.0)
        .focus_default(p)
        .hover(p.hover)
        .press(p.pressed)
        .on_press(move |s: &mut H, tx: &mut Tx| press(s, tx))
        .child(icon(glyph, 14.0).color(p.icon_muted))
}
