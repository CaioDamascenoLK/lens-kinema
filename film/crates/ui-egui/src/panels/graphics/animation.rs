//! Properties ▸ Animation: how the selected graphics come in, go out and move word by word
//! (`graphics.setAnimation`). It is the clip's, so it stands above the layers' own properties.
//!
//! Automation ids: `graphics.animation.enter|exit|by`, `graphics.animation.enterSeconds|exitSeconds`,
//! `graphics.animation.stopWords`.

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::text::NumberField;
use kinema_film_project::{TextAnimation, TextMove, TextUnit, TrackItem};
use serde_json::{Value, json};

/// The rows of the section; what they ask for goes to `actions`.
pub(super) fn rows(ui: &mut egui::Ui, it: &TrackItem, actions: &mut Vec<(String, Value)>) {
    let a = it.graphic.as_deref().and_then(|m| m.animation.clone()).unwrap_or_default();
    let mut set = |params: Value| actions.push(("graphics.setAnimation".into(), params));
    for (key, label, now, time) in [("enter", tl!("In"), a.enter, a.enter_time), ("exit", tl!("Out"), a.exit, a.exit_time)] {
        Field::new(label.to_owned()).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                let entries: Vec<_> = TextMove::ALL.iter().map(|m| Entry::new(*m, way(*m, key == "exit").to_owned())).collect();
                if let Some(m) = Select::new(label.to_owned(), Bind::given(now), &entries).automation_key(format!("graphics.animation.{key}")).show(ui).value() {
                    set(json!({(key): m.id()}));
                }
                if now != TextMove::None {
                    let seconds = NumberField::new(tl!("Duration"), Bind::given(Some(time.seconds())))
                        .range(0.05..=10.0)
                        .scrub_step(0.02)
                        .fixed_decimals(2)
                        .unit("s")
                        .fit(craft::ui::text::NumberFit::Value)
                        .sizing(craft::ui::contract::Sizing::Content)
                        .automation_key(format!("graphics.animation.{key}Seconds"))
                        .show(ui);
                    if let Some(s) = seconds.edit.events.landed().copied().flatten() {
                        set(json!({(format!("{key}Seconds")): s}));
                    }
                }
            });
        });
    }
    let writes = a.enter == TextMove::Typewriter || a.exit == TextMove::Typewriter;
    if (a.enter != TextMove::None || a.exit != TextMove::None) && !writes {
        Field::new(tl!("Move")).show(ui, |ui, _| {
            let entries: Vec<_> = TextUnit::ALL.iter().map(|u| Entry::new(*u, crate::i18n::I18N.t(crate::i18n::lang(), u.label()).to_owned())).collect();
            if let Some(u) = Select::new(tl!("Move"), Bind::given(a.by), &entries).automation_key("graphics.animation.by").show(ui).value() {
                set(json!({"by": u.id()}));
            }
        });
    }
    if follows_words(&a) {
        Field::new(tl!("Words said")).show(ui, |ui, _| {
            if Button::new(tl!("Stop Following")).automation_key("graphics.animation.stopWords").show(ui).clicked() {
                set(json!({"words": false}));
            }
        });
    }
}

fn follows_words(a: &TextAnimation) -> bool {
    a.said.is_some()
}

/// The name of a way in, or of the same way out.
fn way(m: TextMove, out: bool) -> &'static str {
    let name = match (m, out) {
        (TextMove::Left, true) => "To the Left",
        (TextMove::Right, true) => "To the Right",
        _ => m.label(),
    };
    crate::i18n::I18N.t(crate::i18n::lang(), name)
}
