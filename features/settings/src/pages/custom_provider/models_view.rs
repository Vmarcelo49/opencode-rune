//! The dialog's Models section: Fetch models and Add model over the list. Each model folds to its
//! ID and name; open, it shows its limits, whether it takes images and its reasoning variants.

use opencode_i18n::t;
use opencode_ui::focus::FocusExt as _;
use opencode_ui::palette::{Pal, kit};
use opencode_ui::popup::PopupHost;
use opencode_ui::widgets;
use rune::{El, TextStyle, Tx, col, el, icon, row, spacer, text};
use rune_kit::{ButtonVariant, Checkbox};
use rune_theme_opencode::icons as ic;

use super::draft::{EFFORTS, ModelRow, Problem};
use super::machine::{Event, Fetch, Form, Phase};
use super::view::{edit_draft, fetching, icon_button, input, labeled, problem};
use super::dispatch;
use crate::host::SettingsHost;
use crate::pages::NAME;

/// A model's ID, as Secrets shows a secret's name.
const MODEL_ID: TextStyle = TextStyle::new(13.0, 530.0).mono().lh(18.0);

pub(super) fn section<H: SettingsHost + PopupHost + 'static>(s: &H, p: &Pal, form: &Form) -> El {
    let saving = matches!(form.phase, Phase::Saving { .. });
    let k = &kit(p);
    // While it fetches it shows the busy glyph but stays enabled: disabled, or the Loading variant,
    // would take focus from it and the dialog would hand it to the first field. The machine
    // ignores a second press.
    let fetch = widgets::button(t!("rune.settings.customProvider.models.fetch"), ButtonVariant::Neutral);
    let fetch = if fetching(form) { fetch.leading(opencode_ui::style::busy_glyph(k, 16.0)) } else { fetch.icon(&ic::REFRESH) }
        .disabled(saving)
        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::FetchPressed, tx))
        .build(k)
        .key("custom-provider-fetch");
    let add = widgets::button(t!("rune.settings.customProvider.models.add"), ButtonVariant::Neutral)
        .icon(&ic::PLUS)
        .disabled(saving)
        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::AddModelPressed, tx))
        .build(k)
        .key("custom-provider-add-model");
    let header = row()
        .key("custom-provider-models-header")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(t!("rune.settings.customProvider.models")).font(NAME).color(p.text))
        .child(spacer())
        .child(fetch)
        .child(add);
    // A failed fetch says why in the provider's words; models can still be added by hand.
    let status = match &form.fetch {
        Fetch::Failed(error) => Some(note(t!("rune.settings.customProvider.models.fetchFailed", error = error), p.danger)),
        Fetch::Done { added } => Some(note(t!("rune.settings.customProvider.models.fetched", count = added), p.muted)),
        Fetch::Idle | Fetch::Running { .. } => None,
    };
    let list = if form.draft.models.is_empty() {
        note(t!("rune.settings.customProvider.models.empty").to_owned(), p.muted)
    } else {
        let rows = form.draft.models.iter().map(|model| model_row(s, p, form, model, saving)).collect();
        crate::pages::catalog(p, "custom-provider-models", rows)
    };
    col().key("custom-provider-models").w_full().gap(12.0).child(header).children(status).child(list)
}

fn model_row<H: SettingsHost + PopupHost + 'static>(s: &H, p: &Pal, form: &Form, model: &ModelRow, saving: bool) -> El {
    let key = model.key;
    let open = form.expanded == Some(key);
    let id = model.id.text.trim();
    let title = if id.is_empty() { t!("rune.settings.customProvider.model.new") } else { id };
    let name = model.name.text.trim();
    let turn = if open { 0.0 } else { -std::f32::consts::FRAC_PI_2 };
    let toggle = row()
        .key(format!("custom-provider-model-toggle-{key}"))
        .role("button")
        .label(title.to_owned())
        .expanded(open)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(28.0)
        .gap(6.0)
        .center_y()
        .radius(4.0)
        .focus_default(p)
        .on_press(move |s: &mut H, tx: &mut Tx| dispatch(s, Event::ModelToggled { row: key }, tx))
        .child(opencode_ui::style::turn_icon(icon(&ic::FILL_TRIANGLE_DOWN, 16.0).color(p.icon_muted), turn).mirror_in_rtl())
        .child(text(title.to_owned()).font(MODEL_ID).color(p.text).truncate().shrink().min_w(0.0))
        .children((!name.is_empty() && name != id).then(|| text(name.to_owned()).font(widgets::BODY).color(p.muted).truncate().shrink().min_w(0.0)));
    let remove = (!saving).then(|| {
        icon_button::<H>(p, format!("custom-provider-model-remove-{key}"), &ic::OUTLINE_TRASH, t!("rune.settings.customProvider.model.remove"), move |s, tx| {
            dispatch(s, Event::RemoveModelPressed { row: key }, tx)
        })
    });
    let header = row().w_full().py(8.0).gap(8.0).center_y().child(toggle).children(remove);
    let mut card = col().key(format!("custom-provider-model-{key}")).w_full().child(header);
    if open {
        card = card.child(model_fields(s, p, form, model, saving));
    }
    card
}

fn model_fields<H: SettingsHost + PopupHost + 'static>(s: &H, p: &Pal, form: &Form, model: &ModelRow, busy: bool) -> El {
    let key = model.key;
    let problem = problem(form);
    let id_invalid = matches!(problem, Some(Problem::ModelIdMissing { row } | Problem::ModelIdRepeated { row, .. }) if *row == key);
    let limit_invalid = matches!(problem, Some(Problem::LimitInvalid { row }) if *row == key);
    let k = &kit(p);
    let id = input::<H>(&model.id, t!("rune.settings.customProvider.model.id"), "gpt-5", busy, move |form| form.draft.model_mut(key).map(|m| &mut m.id))
        .invalid(id_invalid)
        .build(k)
        .key(format!("custom-provider-model-id-{key}"));
    let name = input::<H>(&model.name, t!("rune.settings.customProvider.model.name"), "", busy, move |form| form.draft.model_mut(key).map(|m| &mut m.name))
        .build(k)
        .key(format!("custom-provider-model-name-{key}"));
    let max_input = input::<H>(&model.max_input, t!("rune.settings.customProvider.model.maxInput"), "200000", busy, move |form| form.draft.model_mut(key).map(|m| &mut m.max_input))
        .invalid(limit_invalid)
        .build(k)
        .key(format!("custom-provider-model-input-{key}"));
    let max_output = input::<H>(&model.max_output, t!("rune.settings.customProvider.model.maxOutput"), "32000", busy, move |form| form.draft.model_mut(key).map(|m| &mut m.max_output))
        .invalid(limit_invalid)
        .build(k)
        .key(format!("custom-provider-model-output-{key}"));
    let images = Checkbox::new(model.images)
        .label(t!("rune.settings.customProvider.model.images"))
        .on_toggle_tx(move |s: &mut H, tx: &mut Tx| {
            edit_draft(s, tx, |draft| {
                if let Some(model) = draft.model_mut(key) {
                    model.images = !model.images;
                }
            })
        })
        .build(k)
        .key(format!("custom-provider-model-images-{key}"));
    col()
        .w_full()
        .pl(22.0)
        .pb(16.0)
        .gap(12.0)
        .child(pair(labeled(p, t!("rune.settings.customProvider.model.id"), id), labeled(p, t!("rune.settings.customProvider.model.name"), name)))
        .child(pair(labeled(p, t!("rune.settings.customProvider.model.maxInput"), max_input), labeled(p, t!("rune.settings.customProvider.model.maxOutput"), max_output)))
        .child(images)
        .child(variants(s, p, model, busy))
}

/// The model's reasoning variants: per row the label OpenCode shows and the effort sent to the API.
fn variants<H: SettingsHost + PopupHost + 'static>(s: &H, p: &Pal, model: &ModelRow, busy: bool) -> El {
    let key = model.key;
    let k = &kit(p);
    let options: Vec<(String, String)> = EFFORTS.iter().map(|effort| ((*effort).to_owned(), (*effort).to_owned())).collect();
    let rows = model.variants.iter().enumerate().map(|(at, variant)| {
        let label = crate::pages::select_cb(s, p, &format!("custom-provider-variant-label-{key}-{at}"), t!("rune.settings.customProvider.model.variants.label"), options.clone(), &variant.label, move |s, picked, tx| {
            edit_draft(s, tx, |draft| {
                if let Some(model) = draft.model_mut(key) {
                    model.pick_label(at, picked);
                }
            })
        });
        let value = input::<H>(&variant.value, t!("rune.settings.customProvider.model.variants.value"), "", busy, move |form| {
            form.draft.model_mut(key).and_then(|m| m.variants.get_mut(at)).map(|v| &mut v.value)
        })
        .build(k)
        .key(format!("custom-provider-variant-value-{key}-{at}"))
        .grow(1.0)
        .shrink()
        .min_w(0.0);
        let remove = icon_button::<H>(p, format!("custom-provider-variant-remove-{key}-{at}"), &ic::XMARK_SMALL, t!("rune.settings.customProvider.model.variants.remove"), move |s, tx| {
            edit_draft(s, tx, |draft| {
                if let Some(model) = draft.model_mut(key) {
                    model.remove_variant(at);
                }
            })
        });
        // A fixed width for the label keeps every row's value field lined up.
        let label = row().w(96.0).child(label);
        row().key(format!("custom-provider-variant-{key}-{at}")).w_full().gap(8.0).center_y().child(label).child(value).children((!busy).then_some(remove))
    });
    let add = crate::pages::ghost_button::<H>(p, &format!("custom-provider-variant-add-{key}"), t!("rune.settings.customProvider.model.variants.add"), Some(&ic::PLUS), true, !busy, move |s, tx| {
        edit_draft(s, tx, |draft| {
            if let Some(model) = draft.model_mut(key) {
                model.add_variant();
            }
        })
    });
    col()
        .w_full()
        .gap(8.0)
        .child(text(t!("rune.settings.customProvider.model.variants")).font(NAME).color(p.text))
        .children(rows)
        .child(row().child(add))
}

/// Two fields side by side, sharing the width.
fn pair(start: El, end: El) -> El {
    row().w_full().gap(12.0).child(el().grow(1.0).shrink().min_w(0.0).child(start)).child(el().grow(1.0).shrink().min_w(0.0).child(end))
}

fn note(words: String, color: rune::Color) -> El {
    text(words).font(widgets::BODY).color(color).wrap().w_full()
}
