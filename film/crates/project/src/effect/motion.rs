//! The Motion floor's effects, offered on the Edit floor's clips.
//!
//! The definitions are made from the Motion registry (`kinema_fx_effects`), so parameters, ranges
//! and defaults are the ones Motion shows; the render crate draws them with the same code
//! (`kinema-film-render`, `vfx::motion`). An effect keeps its Motion id (`ec.stylize.glow`), which
//! no effect of this floor uses.
//!
//! Only effects that work on a clip by itself are listed: not the ones that read another layer, a
//! mask of the layer or the composition's camera, and not the ones this floor already has.

use kinema_film_geom::Vec2;
use kinema_fx_effects::{EffectSpec, PARAM_GROUPS, ParamSpec};
use kinema_fx_project::ParamUi;

use super::{EffectDef, EffectKind, ParamDef, ParamKind};
use crate::keyframe::ParamValue;

/// What every id of a Motion effect starts with.
pub const PREFIX: &str = "ec.";

const PARTICLES: &[&str] = &["Video Effects", "Motion: Particles"];
const LIGHT: &[&str] = &["Video Effects", "Motion: Light and Energy"];
const STYLE: &[&str] = &["Video Effects", "Motion: Style"];
const WARP: &[&str] = &["Video Effects", "Motion: Distort"];
const REVEAL: &[&str] = &["Video Effects", "Motion: Reveal"];

/// Motion Tile's name here, where the reference's Motion Tile is this floor's Clone.
const TILE: &str = "Tile and Mirror";

/// The Motion effects offered here, by folder.
const OFFERED: &[(&[&str], &[&str])] = &[
    (
        PARTICLES,
        &[
            "ec.sim.ccparticleworld",
            "ec.sim.ccparticlesystems2",
            "ec.sim.ccmrmercury",
            "ec.sim.ccsnowfall",
            "ec.sim.ccrainfall",
            "ec.sim.ccbubbles",
            "ec.sim.foam",
            "ec.sim.ccstarburst",
            "ec.sim.ccballaction",
            "ec.sim.ccpixelpolly",
            "ec.sim.ccscatterize",
            "ec.sim.ccdrizzle",
        ],
    ),
    (
        LIGHT,
        &[
            "ec.stylize.glow",
            "ec.generate.advancedlightning",
            "ec.generate.beam",
            "ec.generate.cclightrays",
            "ec.generate.cclightsweep",
            "ec.generate.cclightburst",
            "ec.generate.radiowaves",
            "ec.noise.fractal",
            "ec.noise.turbulent",
            "ec.perspective.ccspotlight",
        ],
    ),
    (
        STYLE,
        &[
            "ec.stylize.cartoon",
            "ec.stylize.ccglass",
            "ec.stylize.ccplastic",
            "ec.stylize.cchextile",
            "ec.stylize.cckaleida",
            "ec.stylize.ccrepetile",
            "ec.stylize.motiontile",
            "ec.stylize.scatter",
            "ec.color.colorama",
            "ec.color.cctoner",
            "ec.generate.ccthreads",
            "ec.blur.cccross",
            "ec.blur.ccradialfast",
            "ec.blur.ccradial",
            "ec.perspective.radialshadow",
        ],
    ),
    (
        WARP,
        &[
            "ec.distort.bulge",
            "ec.distort.ccbender",
            "ec.distort.ccbendit",
            "ec.distort.ccblobbylize",
            "ec.distort.ccflomotion",
            "ec.distort.ccgriddler",
            "ec.distort.ccpageturn",
            "ec.distort.ccripplepulse",
            "ec.distort.ccslant",
            "ec.distort.ccsmear",
            "ec.distort.ccsplit",
            "ec.distort.ccsplit2",
            "ec.distort.cctiler",
            "ec.distort.opticscompensation",
            "ec.distort.polar",
            "ec.perspective.cccylinder",
            "ec.perspective.ccsphere",
        ],
    ),
    (
        REVEAL,
        &[
            "ec.stylize.ccburnfilm",
            "ec.stylize.ccblockload",
            "ec.transition.ccgridwipe",
            "ec.transition.ccjaws",
            "ec.transition.cclightwipe",
            "ec.transition.ccradialscalewipe",
            "ec.transition.cctwister",
            "ec.transition.iriswipe",
            "ec.transition.radialwipe",
        ],
    ),
];

/// Whether `id` is an effect of the Motion floor.
pub fn is_motion(id: &str) -> bool {
    id.starts_with(PREFIX)
}

pub(super) fn defs() -> Vec<EffectDef> {
    OFFERED.iter().flat_map(|(category, ids)| ids.iter().filter_map(|id| Some(def(kinema_fx_effects::find(id)?, category)))).collect()
}

fn def(spec: &'static EffectSpec, category: &'static [&'static str]) -> EffectDef {
    EffectDef {
        id: spec.id,
        name: if spec.id == "ec.stylize.motiontile" { TILE } else { spec.name },
        kind: EffectKind::Video,
        category,
        params: spec.params.iter().filter_map(|p| Some(ParamDef { default: seen(spec.id, p.id).unwrap_or(param(p)?.default), ..param(p)? })).collect(),
        intrinsic: false,
        accelerated: false,
        float32: spec.float,
        yuv: false,
    }
}

/// The parameter as Effect Controls shows it; `None` for what a clip has no use for (another
/// layer, a mask of the layer, a file, internal data), which the effect then renders at its
/// default.
fn param(p: &'static ParamSpec) -> Option<ParamDef> {
    let (kind, default) = match (&p.ui, &p.default) {
        (ParamUi::Slider { min, max, slider_min, slider_max, decimals }, d) => {
            (ParamKind::Float { min: *min, max: *max, soft_min: *slider_min, soft_max: *slider_max, unit: "", decimals: *decimals }, ParamValue::Float(d.as_f64()))
        }
        (ParamUi::Percent, d) => (ParamKind::Float { min: 0.0, max: 100.0, soft_min: 0.0, soft_max: 100.0, unit: "%", decimals: 1 }, ParamValue::Float(d.as_f64())),
        (ParamUi::Number | ParamUi::Pixels, d) => {
            (ParamKind::Float { min: -30_000.0, max: 30_000.0, soft_min: -1000.0, soft_max: 1000.0, unit: "", decimals: 1 }, ParamValue::Float(d.as_f64()))
        }
        (ParamUi::Angle, d) => (ParamKind::Angle, ParamValue::Float(d.as_f64())),
        // "Auto" until the clip's size is known: [`auto_point`] then places it.
        (ParamUi::Point, _) => (ParamKind::Point, ParamValue::Vec2(Vec2::new(f64::NAN, f64::NAN))),
        (ParamUi::Color, d) => (ParamKind::Color, ParamValue::Color(d.as_color())),
        (ParamUi::Checkbox, d) => (ParamKind::Bool, ParamValue::Bool(d.as_bool() || over_the_clip(p.id))),
        (ParamUi::Popup { options }, d) => {
            let options: Vec<&'static str> = options.iter().map(String::as_str).collect();
            (ParamKind::Choice(Vec::leak(options)), ParamValue::Choice(d.as_enum()))
        }
        _ => return None,
    };
    let animatable = matches!(kind, ParamKind::Float { .. } | ParamKind::Angle | ParamKind::Point | ParamKind::Color);
    Some(ParamDef { id: p.id, label: p.name, kind, default, animatable, group: group(p.id) })
}

/// Defaults that show on a full-size video, where Motion's own are barely a haze: rain and snow.
fn seen(effect: &str, param: &str) -> Option<ParamValue> {
    Some(match (effect, param) {
        ("ec.sim.ccrainfall", "size") => ParamValue::Float(4.0),
        ("ec.sim.ccrainfall", "opacity") => ParamValue::Float(60.0),
        // Soft Solid
        ("ec.sim.ccrainfall", "extras/appearance") => ParamValue::Choice(1),
        ("ec.sim.ccsnowfall", "size") => ParamValue::Float(8.0),
        _ => return None,
    })
}

/// Particles and lights are made over the clip, not in its place: in Motion they usually sit on
/// a layer of their own, here on the video itself.
fn over_the_clip(id: &str) -> bool {
    matches!(id.rsplit('/').next(), Some("compositeWithOriginal" | "compositeOnOriginal"))
}

/// The twirl-down a `group/param` id sits in: its outermost group, the one level this floor has.
fn group(id: &'static str) -> Option<&'static str> {
    let (outer, _) = id.split_once('/')?;
    if outer == "advanced" {
        return Some("Advanced");
    }
    Some(PARAM_GROUPS.iter().find(|(key, _)| *key == outer).map_or(outer, |(_, name)| *name))
}

/// Where an "auto" point of a Motion effect goes, as fractions of the frame.
pub(super) fn auto_point(effect: &str, param: &str) -> Option<(f64, f64)> {
    if !is_motion(effect) {
        return None;
    }
    let p = kinema_fx_effects::find(effect)?.params.iter().find(|p| p.id == param)?;
    match (&p.ui, &p.default) {
        (ParamUi::Point, kinema_fx_keyframe::Value::Vec2([x, y])) => Some((*x, *y)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::{effect_defs, find_effect};

    #[test]
    fn every_offered_effect_exists_with_a_name_of_its_own() {
        for id in OFFERED.iter().flat_map(|(_, ids)| *ids) {
            let d = find_effect(id).unwrap_or_else(|| panic!("{id} is not in the Motion registry"));
            assert!(!d.params.is_empty(), "{id} has no parameters");
            let same: Vec<_> = effect_defs().iter().filter(|o| o.id != d.id && o.kind == EffectKind::Video && o.name.eq_ignore_ascii_case(d.name)).map(|o| o.id).collect();
            assert!(same.is_empty(), "{id} “{}” has the name of {same:?}", d.name);
        }
    }

    #[test]
    fn groups_have_display_names() {
        for d in defs() {
            for p in &d.params {
                assert!(p.group.is_none_or(|g| g.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit())), "{}: group {:?}", d.id, p.group);
            }
        }
    }

    #[test]
    fn a_lightning_starts_where_motion_puts_it() {
        let mut e = find_effect("ec.generate.advancedlightning").unwrap().instance();
        crate::resolve_auto_points(&mut e, (1000, 500), (1000, 500));
        assert_eq!(e.param("origin").unwrap().value, ParamValue::Vec2(Vec2::new(250.0, 100.0)));
        let particles = find_effect("ec.sim.ccparticleworld").unwrap();
        assert_eq!(particles.param("extras/compositeWithOriginal").unwrap().default, ParamValue::Bool(true), "over the clip");
    }
}
