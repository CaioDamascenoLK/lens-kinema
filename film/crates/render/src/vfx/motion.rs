//! The Motion floor's effects on an Edit clip: the clip's picture is handed to the Motion effect
//! as a layer the size of the clip, and what comes back is cut to the clip's frame.
//!
//! Motion effects work on premultiplied sRGB values, this floor on premultiplied linear light, so
//! the pixels are converted on the way in and out.

use kinema_film_color::{linear_to_srgb, srgb_to_linear};
use kinema_film_project::{EffectInstance, ParamValue};
use kinema_film_time::Tick;
use kinema_fx_effects::{Buf, EffectCtx, EffectEnv, EffectHost, EffectSpec, LayerPixels, Params};
use kinema_fx_keyframe::Value;
use rayon::prelude::*;

use crate::effects::FxCtx;
use crate::image::Image;

/// Applies the Motion effect of `e`; `false` when Motion has none of that id.
pub(super) fn apply(img: &mut Image, e: &EffectInstance, cx: &FxCtx) -> bool {
    let Some(spec) = kinema_fx_effects::find(&e.effect) else { return false };
    let scale = f64::from(cx.px_scale.max(f32::EPSILON));
    let size = [img.w as f64 / scale, img.h as f64 / scale];
    let clip = Clip { spec, e, size, now: cx.t, seconds: cx.seconds };
    let params = clip.params(cx.t);
    let env = EffectEnv { host: Some(&clip), comp_time: cx.seconds, frame_rate: cx.frame_rate, float_depth: true, ..EffectEnv::default() };
    let ctx = EffectCtx { params: &params, time: cx.seconds, layer_size: size, seed: seed(&e.effect), adjustment: false, env };
    let out = kinema_fx_effects::apply(spec, &ctx, Buf { img: to_motion(img), offset: [0.0, 0.0], scale });
    let clip_under = ALONE.contains(&spec.id).then(|| img.clone());
    from_motion(img, &out, scale);
    if let Some(under) = clip_under {
        img.px.par_chunks_exact_mut(4).zip(under.px.par_chunks_exact(4)).for_each(|(top, bottom)| {
            let keep = 1.0 - top[3].clamp(0.0, 1.0);
            top.iter_mut().zip(bottom).for_each(|(t, b)| *t += b * keep);
        });
    }
    true
}

/// Particles that take the layer's place in Motion with no switch to keep it: here they go over the
/// clip, as the other particle effects do.
const ALONE: &[&str] = &["ec.sim.ccparticlesystems2", "ec.sim.ccmrmercury", "ec.sim.foam"];

/// The clip as the effect's layer: its parameters at any time, for effects that look back at what
/// they were (a particle keeps the birth rate and place it was made with).
struct Clip<'a> {
    spec: &'static EffectSpec,
    e: &'a EffectInstance,
    size: [f64; 2],
    /// The time keyframes are read at, and the seconds since the clip's start it stands for.
    now: Tick,
    seconds: f64,
}

impl Clip<'_> {
    fn tick(&self, layer_time: f64) -> Tick {
        self.now + Tick::from_seconds_f64(layer_time - self.seconds)
    }

    /// Every parameter Motion declares: the clip's value, or Motion's default for the ones Effect
    /// Controls leaves out.
    fn params(&self, t: Tick) -> Params {
        let values = self.spec.params.iter().map(|p| (p.id.to_string(), self.value(p.id, t).unwrap_or_else(|| kinema_fx_effects::default_value(p, self.size))));
        Params { values: values.collect() }
    }

    fn value(&self, id: &str, t: Tick) -> Option<Value> {
        Some(match self.e.param(id)?.value_at(t) {
            ParamValue::Float(v) => Value::Scalar(v),
            // A point nobody placed yet stays at Motion's default.
            ParamValue::Vec2(v) if v.x.is_finite() && v.y.is_finite() => Value::Vec2([v.x, v.y]),
            ParamValue::Color(c) => Value::Color(c.map(f64::from)),
            ParamValue::Bool(b) => Value::Bool(b),
            ParamValue::Choice(i) => Value::Enum(i),
            _ => return None,
        })
    }
}

impl EffectHost for Clip<'_> {
    fn layer(&self, _: u64, _: bool) -> Option<LayerPixels> {
        None
    }
    fn audio(&self, _: u64, _: f64, _: usize, _: u32) -> Option<Vec<f32>> {
        None
    }
    fn params_at(&self, layer_time: f64) -> Option<Params> {
        Some(self.params(self.tick(layer_time)))
    }
    fn param_at(&self, _: usize, id: &str, layer_time: f64) -> Option<Value> {
        self.value(id, self.tick(layer_time))
    }
    fn param_is_static(&self, _: usize, id: &str) -> bool {
        self.e.param(id).is_none_or(|p| !p.moves())
    }
}

/// The same for every frame of a clip and every render of it.
fn seed(effect: &str) -> u32 {
    effect.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

fn map_straight(p: [f32; 4], f: impl Fn(f32) -> f32) -> [f32; 4] {
    let a = p[3];
    if a <= 0.0 {
        return [0.0; 4];
    }
    [f((p[0] / a).max(0.0)) * a, f((p[1] / a).max(0.0)) * a, f((p[2] / a).max(0.0)) * a, a]
}

fn to_motion(img: &Image) -> kinema_fx_effects::Image {
    let data = img.px.par_chunks_exact(4).map(|p| map_straight([p[0], p[1], p[2], p[3]], linear_to_srgb)).collect();
    kinema_fx_effects::Image { width: img.w as u32, height: img.h as u32, data }
}

/// Copies `out` back over `img`, which keeps its size: a glow or a shadow that grew the layer is cut at
/// the clip's frame. The effect may have moved the picture inside its buffer or worked at another
/// scale.
fn from_motion(img: &mut Image, out: &Buf, scale: f64) {
    let (w, h) = (out.img.width as usize, out.img.height as usize);
    let ratio = if out.scale > 0.0 { out.scale / scale } else { 1.0 };
    let same = (ratio - 1.0).abs() < 1e-9 && out.offset.iter().all(|o| o.fract().abs() < 1e-6);
    let row = img.w * 4;
    let at = |x: i64, y: i64| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 { [0.0; 4] } else { out.img.data[y as usize * w + x as usize] }
    };
    img.px.par_chunks_mut(row).enumerate().for_each(|(y, line)| {
        for (x, px) in line.chunks_exact_mut(4).enumerate() {
            let p = if same {
                at(x as i64 + out.offset[0].round() as i64, y as i64 + out.offset[1].round() as i64)
            } else {
                // Pixel centres: the buffer's pixel (i, j) covers i..i + 1.
                let (bx, by) = ((x as f64 + 0.5) * ratio + out.offset[0] - 0.5, (y as f64 + 0.5) * ratio + out.offset[1] - 0.5);
                let (x0, y0) = (bx.floor(), by.floor());
                let (fx, fy) = ((bx - x0) as f32, (by - y0) as f32);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
                std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
            };
            px.copy_from_slice(&map_straight(p, srgb_to_linear));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinema_film_project::{effect_defs, find_effect, resolve_auto_points};

    /// A bright square on grey, like a face in a shot.
    fn picture(w: usize, h: usize) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = if x > w / 3 && x < w * 2 / 3 && y > h / 3 && y < h * 2 / 3 { 0.95 } else { 0.1 + 0.2 * (x as f32 / w as f32) };
                img.px[(y * w + x) * 4..][..4].copy_from_slice(&[v, v * 0.8, v * 0.6, 1.0]);
            }
        }
        img
    }

    fn cx(seconds: f64, px_scale: f32) -> FxCtx<'static> {
        FxCtx {
            t: Tick::from_seconds_f64(seconds),
            px_scale,
            mask_scale: px_scale,
            seconds,
            timecode: "",
            clip_name: "",
            project: None,
            env: None,
            frame_rate: 30.0,
            working: kinema_film_color::WorkingSpace::default(),
        }
    }

    #[test]
    fn the_picture_survives_the_trip_through_motion() {
        let img = picture(64, 36);
        let mut back = img.clone();
        from_motion(&mut back, &Buf { img: to_motion(&img), offset: [0.0, 0.0], scale: 1.0 }, 1.0);
        assert!(img.px.iter().zip(&back.px).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    /// Every offered effect renders a clip of the same size, without NaNs, and is not left out.
    #[test]
    fn every_motion_effect_renders_on_a_clip() {
        let (w, h) = (160usize, 90usize);
        let mut idle = Vec::new();
        for d in effect_defs().iter().filter(|d| kinema_film_project::effect::motion::is_motion(d.id)) {
            let mut e = d.instance();
            resolve_auto_points(&mut e, (640, 360), (640, 360));
            let before = picture(w, h);
            let mut img = before.clone();
            assert!(super::super::apply(&mut img, &e, &cx(1.0, 0.25)), "{} is not dispatched", d.id);
            assert_eq!((img.w, img.h, img.px.len()), (w, h, w * h * 4), "{}", d.id);
            assert!(img.px.iter().all(|v| v.is_finite()), "{} makes NaN", d.id);
            if img.px.iter().zip(&before.px).all(|(a, b)| (a - b).abs() < 2e-3) {
                idle.push(d.id);
            }
        }
        println!("no change at the defaults: {idle:?}");
    }

    #[test]
    fn glow_brightens_around_the_light_and_keeps_the_frame() {
        let mut e = find_effect("ec.stylize.glow").unwrap().instance();
        resolve_auto_points(&mut e, (160, 90), (160, 90));
        let before = picture(160, 90);
        let mut img = before.clone();
        assert!(apply(&mut img, &e, &cx(0.0, 1.0)));
        let sum = |i: &Image| i.px.iter().sum::<f32>();
        assert!(sum(&img) > sum(&before) * 1.01, "{} -> {}", sum(&before), sum(&img));
    }

    #[test]
    fn particles_fly_over_the_clip() {
        for id in ["ec.sim.ccparticleworld", "ec.sim.ccparticlesystems2", "ec.sim.foam"] {
            let e = find_effect(id).unwrap().instance();
            let before = picture(160, 90);
            let (mut early, mut late) = (before.clone(), before.clone());
            apply(&mut early, &e, &cx(0.5, 1.0));
            apply(&mut late, &e, &cx(1.5, 1.0));
            assert_ne!(early.px, late.px, "{id}: the particles move");
            assert!(late.px[..4].iter().zip(&before.px).all(|(a, b)| (a - b).abs() < 1e-3), "{id}: the clip stays under them");
        }
    }

    /// `SHEET=out.png cargo test -p kinema-film-render --lib -- --ignored motion_contact_sheet`:
    /// every offered effect at its defaults, to look at.
    #[test]
    #[ignore = "writes a picture to look at"]
    fn motion_contact_sheet() {
        let Ok(path) = std::env::var("SHEET") else { return };
        let (w, h, columns) = (320usize, 180usize, 8usize);
        let defs: Vec<_> = effect_defs().iter().filter(|d| kinema_film_project::effect::motion::is_motion(d.id)).collect();
        let mut sheet = image::RgbaImage::new((w * columns) as u32, (h * defs.len().div_ceil(columns)) as u32);
        for (i, d) in defs.iter().enumerate() {
            let mut e = d.instance();
            resolve_auto_points(&mut e, (1920, 1080), (1920, 1080));
            let mut img = picture(w, h);
            let started = std::time::Instant::now();
            apply(&mut img, &e, &cx(2.0, w as f32 / 1920.0));
            println!("{i} {} {:?}", d.name, started.elapsed());
            for (n, p) in img.px.chunks_exact(4).enumerate() {
                let c = map_straight([p[0], p[1], p[2], p[3]], linear_to_srgb).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
                sheet.put_pixel((i % columns * w + n % w) as u32, (i / columns * h + n / w) as u32, image::Rgba([c[0], c[1], c[2], 255]));
            }
        }
        sheet.save(path).unwrap();
    }
}
