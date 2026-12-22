//! A graphic clip's ready-made animation ([`TextAnimation`]): its layers taken apart into the
//! words or letters that move on their own, each where the animation has it at one moment. Only
//! what is drawn is moved: selection boxes, pins and alignment use the layers at rest.

use std::ops::Range;

use kinema_film_captions::burn::word_look;
use kinema_film_geom::Vec2;
use kinema_film_project::graphic::{LayerContent, LayerSpec};
use kinema_film_project::{Pose, TextAnimation, TextUnit};
use kinema_film_text::Layout;
use kinema_film_time::Tick;

use super::{layer_local_bounds, text_layout};

/// `specs` as they are drawn at `u` from the start of a clip `d` long.
pub(super) fn animate(a: &TextAnimation, specs: Vec<LayerSpec>, u: Tick, d: Tick, canvas: (u32, u32)) -> Vec<LayerSpec> {
    if a.is_still() {
        return specs;
    }
    specs.into_iter().flat_map(|s| animate_layer(a, s, u, d, canvas)).collect()
}

fn animate_layer(a: &TextAnimation, spec: LayerSpec, u: Tick, d: Tick, canvas: (u32, u32)) -> Vec<LayerSpec> {
    let whole = a.pose(0, 1, u, d);
    let text = match &spec.content {
        LayerContent::Text(t) if !t.text.trim().is_empty() => t.clone(),
        // a shape moves in one piece
        _ => {
            let bounds = layer_local_bounds(&spec);
            return vec![posed(spec, whole, center(bounds), canvas.1 as f32 * 0.06)];
        }
    };
    let said = a.said.as_ref().filter(|s| s.look != kinema_film_project::CaptionAnimation::None);
    if a.unit() == TextUnit::Whole && said.is_none() {
        let bounds = layer_local_bounds(&spec);
        return vec![posed(spec, whole, center(bounds), text.size)];
    }
    let layout = text_layout(&text);
    let words = words(&text.text);
    let parts = if a.unit() == TextUnit::Letter { letters(&layout, &text.text) } else { words.clone() };
    let poses: Vec<Pose> = match a.unit() {
        TextUnit::Whole => vec![whole; parts.len()],
        _ => (0..parts.len()).map(|i| a.pose(i, parts.len(), u, d)).collect(),
    };
    if said.is_none() && poses.iter().all(|p| *p == Pose::IN_PLACE) {
        return vec![spec];
    }
    let mut out = Vec::with_capacity(parts.len() + 1);
    // the box and the lines under and through the text stay in one piece, there with the first part
    let mut base = spec.clone();
    base.only = Some(0..0);
    base.transform.opacity *= poses.iter().map(|p| p.opacity).fold(0.0, f64::max) as f32;
    out.push(base);
    for (range, pose) in parts.iter().zip(&poses) {
        let bounds = part_bounds(&layout, range);
        let mut part = spec.clone();
        part.appearance.background = None;
        part.only = Some(range.clone());
        let mut pose = *pose;
        // a letter looks as its word does, about its word's middle
        let mut about = center(bounds);
        if let Some(said) = said
            && let Some(i) = words.iter().position(|w| w.start <= range.start && range.start < w.end)
        {
            let starts = &said.words.starts;
            let at = |i: usize| starts.get(i).copied();
            // a word added since it was said looks still
            if let Some(start) = at(i) {
                let current = u >= start && at(i + 1).is_none_or(|next| u < next);
                let look = word_look(said.look, (u - start).seconds() as f32, current);
                let color = said.highlight.map(|v| f32::from(v) / 255.0);
                let word = part_bounds(&layout, &words[i]);
                if look.lit {
                    paint(&mut part, color);
                }
                if look.boxed && range.start == words[i].start {
                    let mut under = spec.clone();
                    under.only = Some(words[i].clone());
                    under.appearance.fill = None;
                    under.appearance.gradient = None;
                    under.appearance.strokes = Vec::new();
                    under.appearance.shadow = None;
                    under.appearance.background = Some((color, text.size * 0.1, text.size * 0.16));
                    under.transform.opacity *= pose.opacity as f32;
                    clear_runs(&mut under);
                    out.push(under);
                }
                about = center(word);
                pose = pose.and(Pose { x: 0.0, y: -f64::from(look.lift), scale: f64::from(look.size), opacity: if look.shown { 1.0 } else { 0.0 } });
            }
        }
        if pose.opacity > 0.0 {
            out.push(posed(part, pose, about, text.size));
        }
    }
    out
}

fn center(b: [f32; 4]) -> Vec2 {
    Vec2::new(f64::from(b[0] + b[2]) / 2.0, f64::from(b[1] + b[3]) / 2.0)
}

/// `spec` in `pose` about its point `c` (layer pixels); `unit` is the pose's text height.
fn posed(mut spec: LayerSpec, pose: Pose, c: Vec2, unit: f32) -> LayerSpec {
    if pose == Pose::IN_PLACE {
        return spec;
    }
    let k = pose.scale.max(1e-3);
    let unit = f64::from(unit);
    let t = &mut spec.transform;
    // A point p goes to c + k (p - c) + offset: the layer's own scale times k, about a moved anchor.
    let moved = |anchor: f64, c: f64, off: f64| (anchor - c * (1.0 - k) - off) / k;
    t.anchor = Vec2::new(moved(t.anchor.x, c.x, pose.x * unit), moved(t.anchor.y, c.y, pose.y * unit));
    t.scale = Vec2::new(t.scale.x * k, t.scale.y * k);
    t.opacity *= pose.opacity.clamp(0.0, 1.0) as f32;
    spec
}

/// The whole part in one colour, whatever the characters' own.
fn paint(spec: &mut LayerSpec, color: [f32; 4]) {
    spec.appearance.fill = Some(color);
    spec.appearance.gradient = None;
    clear_runs(spec);
}

/// No character with a colour of its own.
fn clear_runs(spec: &mut LayerSpec) {
    if let LayerContent::Text(t) = &mut spec.content {
        t.runs.iter_mut().for_each(|(_, style)| style.fill = None);
    }
}

/// The words of `text`, as bytes of it.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut open = false;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            open = false;
        } else if open {
            if let Some(w) = out.last_mut() {
                w.end = i + c.len_utf8();
            }
        } else {
            open = true;
            out.push(i..i + c.len_utf8());
        }
    }
    out
}

/// The letters drawn, as bytes of `text`: what the font sets as one glyph (an accent on its
/// letter, a ligature) stays together.
fn letters(layout: &Layout, text: &str) -> Vec<Range<usize>> {
    let mut starts: Vec<usize> = layout.glyphs.iter().map(|g| g.cluster).collect();
    starts.sort_unstable();
    starts.dedup();
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain([text.len()]).collect();
    starts.into_iter().zip(ends).map(|(a, b)| a..b).filter(|r| text.get(r.clone()).is_some_and(|s| !s.trim().is_empty())).collect()
}

/// The box of the characters `range`, in layer pixels.
pub(super) fn part_bounds(layout: &Layout, range: &Range<usize>) -> [f32; 4] {
    let rects = layout.selection_rects(range.start, range.end);
    let Some(first) = rects.first() else { return layout.bounds };
    rects.iter().fold(*first, |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphic_clip::{layer_matrix, render_graphic};
    use crate::image::Image;
    use kinema_film_project::graphic::{eval_layer, new_text_layer};
    use kinema_film_project::{CaptionAnimation, CaptionWords, GraphicMeta, SaidWords, TextMove, TrackItem};

    fn sec(s: f64) -> Tick {
        Tick::from_seconds_f64(s)
    }

    fn title(a: TextAnimation) -> TrackItem {
        let mut item = crate::graphic_clip::tests::graphic_item(vec![new_text_layer("Oi mundo novo", Vec2::new(40.0, 120.0), 48.0)]);
        item.duration = sec(4.0);
        item.graphic = Some(Box::new(GraphicMeta { animation: Some(a), ..Default::default() }));
        item
    }

    fn draw(item: &TrackItem, s: f64) -> Image {
        let mut img = Image::new(480, 180);
        render_graphic(item, item.source_in + sec(s), (480, 180), &kinema_film_geom::Affine::IDENTITY, &mut img);
        img
    }

    fn ink(img: &Image) -> f32 {
        img.px.iter().skip(3).step_by(4).sum()
    }

    #[test]
    fn words_and_letters_are_the_ones_on_screen() {
        assert_eq!(words("Oi  mundo\nnovo"), [0..2, 4..9, 10..14]);
        let Some(spec) = eval_layer(&new_text_layer("Olá, já", Vec2::ZERO, 40.0), Tick::ZERO, (100, 100)) else { panic!() };
        let LayerContent::Text(t) = &spec.content else { panic!() };
        let parts = letters(&text_layout(t), &t.text);
        assert_eq!(parts.iter().map(|r| &t.text[r.clone()]).collect::<Vec<_>>(), ["O", "l", "á", ",", "j", "á"]);
    }

    /// The text apart and put together again is the text: at rest nothing changes.
    #[test]
    fn at_rest_the_parts_make_the_whole_text() {
        let still = draw(&title(TextAnimation::default()), 2.0);
        for by in TextUnit::ALL {
            let a = TextAnimation { enter: TextMove::Pop, exit: TextMove::Fade, by, ..Default::default() };
            assert_eq!(draw(&title(a), 2.0).px, still.px, "{by:?}");
        }
        // with a karaoke look every word is drawn on its own, in its place
        let words = CaptionWords { duration: sec(4.0), starts: vec![sec(0.0), sec(1.0), sec(2.0)] };
        let said = SaidWords { look: CaptionAnimation::Karaoke, highlight: [255; 4], words };
        let apart = draw(&title(TextAnimation { said: Some(said), ..Default::default() }), 2.5);
        assert!((ink(&apart) - ink(&still)).abs() < ink(&still) * 0.02, "{} {}", ink(&apart), ink(&still));
    }

    #[test]
    fn a_typewriter_writes_and_the_way_out_empties_the_frame() {
        let a = TextAnimation { enter: TextMove::Typewriter, exit: TextMove::Fade, enter_time: sec(1.0), exit_time: sec(0.5), ..Default::default() };
        let item = title(a);
        let (first, half, all, last) = (ink(&draw(&item, 0.0)), ink(&draw(&item, 0.5)), ink(&draw(&item, 2.0)), ink(&draw(&item, 3.99)));
        assert!(first > 0.0 && first < half && half < all, "{first} {half} {all}");
        assert!(last < all * 0.1, "{last}");
    }

    #[test]
    fn the_word_said_takes_the_highlight_colour() {
        let words = CaptionWords { duration: sec(4.0), starts: vec![sec(0.0), sec(1.0), sec(2.0)] };
        for look in [CaptionAnimation::Highlight, CaptionAnimation::Bounce, CaptionAnimation::Box, CaptionAnimation::Karaoke] {
            let said = SaidWords { look, highlight: [255, 0, 0, 255], words: words.clone() };
            let img = draw(&title(TextAnimation { said: Some(said), ..Default::default() }), 1.6);
            let red = |x0: usize, x1: usize| (0..img.h).flat_map(|y| (x0..x1).map(move |x| (y * img.w + x) * 4)).filter(|i| img.px[*i] > 0.5 && img.px[*i + 1] < 0.1).count();
            // "mundo" starts about 100 px in, "novo" about 260
            assert!(red(100, 250) > 50, "{look:?}");
            assert_eq!(red(290, 480), 0, "{look:?}: not said yet");
        }
    }

    #[test]
    fn a_part_grows_about_its_middle() {
        let Some(spec) = eval_layer(&new_text_layer("Oi", Vec2::new(200.0, 100.0), 40.0), Tick::ZERO, (400, 200)) else { panic!() };
        let c = Vec2::new(30.0, -10.0);
        let before = layer_matrix(&spec).apply(c);
        let after = layer_matrix(&posed(spec, Pose { x: 0.5, y: -1.0, scale: 1.7, opacity: 1.0 }, c, 40.0)).apply(c);
        assert!((after.x - before.x - 20.0).abs() < 1e-6 && (after.y - before.y + 40.0).abs() < 1e-6, "{before:?} {after:?}");
    }
}
