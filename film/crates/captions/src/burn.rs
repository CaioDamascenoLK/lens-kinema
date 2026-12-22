//! Caption layout and burn-in.
//!
//! [`overlay`] lays out the caption showing on a track at a time with the track's
//! [`CaptionStyle`] (font style, size relative to a 1080-line frame, colour, background box, outline,
//! alignment, anchor and margin; WebVTT `line:N%` and `align:` cue settings override the style)
//! and rasterises it into a small premultiplied linear-light RGBA [`Overlay`] positioned in the
//! frame. Renderers composite overlays over the finished picture.

use kinema_film_color::srgb_to_linear;
use kinema_film_project::{Caption, CaptionAlign, CaptionAnchor, CaptionAnimation, CaptionStyle, CaptionTrack, Sequence};
use kinema_film_time::{TICKS_PER_SECOND, Tick};

use kinema_film_text::{ParagraphStyle, TextStyle, layout, render};

/// Caption overlays are transient render resources, not source images. Keep one cue from
/// materialising an unbounded mask or RGBA buffer.
const MAX_OVERLAY_PIXELS: usize = 16 << 20;
const MAX_CAPTION_SIZE_1080: f32 = 256.0;
const MAX_OUTLINE_RADIUS: f32 = 64.0;

/// A rendered caption: premultiplied linear-light RGBA f32 pixels at `(x, y)` in the frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Overlay {
    /// Composite over a premultiplied RGBA f32 canvas of `cw`×`ch` pixels.
    pub fn composite_onto(&self, canvas: &mut [f32], cw: usize, ch: usize) {
        for y in 0..self.h {
            let cy = self.y + y as i32;
            if cy < 0 || cy >= ch as i32 {
                continue;
            }
            for x in 0..self.w {
                let cx = self.x + x as i32;
                if cx < 0 || cx >= cw as i32 {
                    continue;
                }
                let s = &self.px[(y * self.w + x) * 4..(y * self.w + x) * 4 + 4];
                if s[3] <= 0.0 {
                    continue;
                }
                let i = (cy as usize * cw + cx as usize) * 4;
                let k = 1.0 - s[3];
                for c in 0..4 {
                    canvas[i + c] = s[c] + canvas[i + c] * k;
                }
            }
        }
    }
}

/// The caption face: the track's font family (Inter when empty or not installed) in the track's
/// font style (SemiBold when empty) at `px`.
fn caption_style(font: &str, font_style: &str, px: f32) -> TextStyle {
    let family = if font.trim().is_empty() { kinema_film_text::fonts::DEFAULT_FAMILY } else { font.trim() };
    let style = if font_style.trim().is_empty() { "SemiBold" } else { font_style.trim() };
    TextStyle { family: family.into(), style: style.into(), size: px, ..Default::default() }
}

fn lin(c: [u8; 4]) -> [f32; 4] {
    let a = c[3] as f32 / 255.0;
    [srgb_to_linear(c[0] as f32 / 255.0) * a, srgb_to_linear(c[1] as f32 / 255.0) * a, srgb_to_linear(c[2] as f32 / 255.0) * a, a]
}

/// Word-wrap one line to `max_w` pixels.
fn wrap(line: &str, ts: &TextStyle, max_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in line.split(' ') {
        let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if !cur.is_empty() && kinema_film_text::measure(&cand, ts) > max_w {
            out.push(std::mem::take(&mut cur));
            cur = word.to_string();
        } else {
            cur = cand;
        }
    }
    out.push(cur);
    out
}

/// Placement overrides from WebVTT cue settings.
fn vtt_overrides(settings: &str) -> (Option<f32>, Option<CaptionAlign>) {
    let mut line = None;
    let mut align = None;
    for kv in settings.split_whitespace() {
        let Some((k, v)) = kv.split_once(':') else { continue };
        match k {
            "line" => {
                let v = v.split(',').next().unwrap_or("");
                if let Some(p) = v.strip_suffix('%').and_then(|p| p.parse::<f32>().ok()) {
                    line = Some((p / 100.0).clamp(0.0, 1.0));
                }
            }
            "align" => {
                align = match v {
                    "start" | "left" => Some(CaptionAlign::Left),
                    "end" | "right" => Some(CaptionAlign::Right),
                    "center" | "middle" => Some(CaptionAlign::Center),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    (line, align)
}

/// The lines of a caption laid out for a frame, in its pixels.
struct Block {
    ts: TextStyle,
    px: f32,
    scale: f32,
    lines: Vec<String>,
    xs: Vec<f32>,
    widths: Vec<f32>,
    top: f32,
    lh: f32,
    pad_x: f32,
    asc: f32,
    desc: f32,
}

impl Block {
    /// The rectangle of the lines with their box: left, top, right, bottom.
    fn bounds(&self) -> [f32; 4] {
        let left = self.xs.iter().map(|x| x - self.pad_x).fold(f32::MAX, f32::min);
        let right = self.xs.iter().zip(&self.widths).map(|(x, lw)| x + lw + self.pad_x).fold(f32::MIN, f32::max);
        [left, self.top, right, self.top + self.lh * self.lines.len() as f32]
    }
}

fn block(c: &Caption, style: &CaptionStyle, w: usize, h: usize) -> Option<Block> {
    if w == 0 || h == 0 {
        return None;
    }
    let scale = h as f32 / 1080.0;
    let px = (style.size.clamp(4.0, MAX_CAPTION_SIZE_1080) * scale).clamp(4.0f32.min(h as f32), h as f32);
    let max_w = w as f32 * 0.9;
    let ts = caption_style(&style.font, &style.font_style, px);
    let mut lines: Vec<String> = Vec::new();
    // (speaker names are metadata; like Premiere, they are not burned in)
    for l in c.plain_lines() {
        lines.extend(wrap(l.trim(), &ts, max_w));
    }
    lines.retain(|l| !l.is_empty());
    if lines.is_empty() {
        return None;
    }
    let vm = kinema_film_text::fonts::face(kinema_film_text::resolve(&ts.family, &ts.style).face).metrics(px);
    let (asc, desc) = (vm.ascent, vm.descent);
    let lh = px * style.line_spacing.clamp(0.8, 4.0);
    let pad_x = (px * 0.3).round();
    let block_h = lh * lines.len() as f32;
    let (line_override, align_override) = vtt_overrides(&c.settings);
    let align = align_override.unwrap_or(style.align);
    let margin = style.margin.clamp(0.0, 0.45) * h as f32;
    let widths: Vec<f32> = lines.iter().map(|l| kinema_film_text::measure(l, &ts)).collect();
    let widest = widths.iter().copied().fold(0.0, f32::max);
    // a caption dragged in the monitor stands around its place; a cue's own `line:` still wins, as over the anchor
    let place = style.position.filter(|p| p[0].is_finite() && p[1].is_finite() && line_override.is_none());
    let top = match (line_override, place, style.anchor) {
        (Some(f), _, _) => (f * h as f32).min(h as f32 - block_h),
        (None, Some(p), _) => (p[1].clamp(0.0, 1.0) * h as f32 - block_h / 2.0).min(h as f32 - block_h),
        (None, None, CaptionAnchor::Top) => margin,
        (None, None, CaptionAnchor::Middle) => (h as f32 - block_h) / 2.0,
        (None, None, CaptionAnchor::Bottom) => h as f32 - margin - block_h,
    }
    .max(0.0)
    .round();
    let side = w as f32 * 0.05;
    let xs: Vec<f32> = widths
        .iter()
        .map(|&lw| match (place, align) {
            (Some(p), align) => {
                let middle = p[0].clamp(0.0, 1.0) * w as f32;
                match align {
                    CaptionAlign::Left => middle - widest / 2.0,
                    CaptionAlign::Right => middle + widest / 2.0 - lw,
                    CaptionAlign::Center => middle - lw / 2.0,
                }
            }
            (None, CaptionAlign::Left) => side + pad_x,
            (None, CaptionAlign::Right) => w as f32 - side - pad_x - lw,
            (None, CaptionAlign::Center) => (w as f32 - lw) / 2.0,
        })
        .collect();
    Some(Block { ts, px, scale, lines, xs, widths, top, lh, pad_x, asc, desc })
}

/// Where a caption stands in a `w`×`h` frame, its box included: left, top, right, bottom.
pub fn caption_bounds(c: &Caption, style: &CaptionStyle, w: usize, h: usize) -> Option<[f32; 4]> {
    block(c, style, w, h).map(|b| b.bounds())
}

/// How one word is drawn at a moment of its caption.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub shown: bool,
    pub lit: bool,
    pub boxed: bool,
    /// Size against the still text, about the word's middle.
    pub size: f32,
    /// Upwards, in font sizes.
    pub lift: f32,
}

const STILL: Look = Look { shown: true, lit: false, boxed: false, size: 1.0, lift: 0.0 };
/// How long a word takes to pop up or hop, in seconds.
const MOVE_SECONDS: f32 = 0.22;
/// The most a word grows past its still size, and the most it lifts: the room kept around the text for it.
const MOST_GROWTH: f32 = 0.22;
const MOST_LIFT: f32 = 0.16;

/// The look of word `i`, whose turn began `since` seconds ago (before its turn: negative); `current` while it is said.
pub fn word_look(animation: CaptionAnimation, since: f32, current: bool) -> Look {
    let begun = since >= 0.0;
    let u = (since / MOVE_SECONDS).clamp(0.0, 1.0);
    match animation {
        CaptionAnimation::None => STILL,
        CaptionAnimation::Highlight => Look { lit: current, ..STILL },
        CaptionAnimation::Box => Look { boxed: current, ..STILL },
        CaptionAnimation::Karaoke => Look { lit: begun, ..STILL },
        CaptionAnimation::Bounce if current => {
            // up and back once, settling a little larger than the others
            let hop = (u * std::f32::consts::PI).sin();
            Look { lit: true, size: 1.0 + 0.08 * u + 0.12 * hop, lift: 0.14 * hop, ..STILL }
        }
        CaptionAnimation::Bounce => STILL,
        // from small, a little past its size, and back
        CaptionAnimation::Pop => Look { shown: begun, size: 0.55 + 0.45 * u + 0.35 * (u * std::f32::consts::PI).sin() * u, ..STILL },
    }
}

/// Fill a rectangle of corner `radius` into the coverage mask `m` of `ow`×`oh` pixels at (`ox`, `oy`).
fn fill_round(m: &mut [f32], (ow, oh): (usize, usize), (ox, oy): (i32, i32), r: [f32; 4], radius: f32) {
    let radius = radius.min((r[2] - r[0]) / 2.0).min((r[3] - r[1]) / 2.0).max(0.0);
    let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
    let (hx, hy) = ((r[2] - r[0]) / 2.0 - radius, (r[3] - r[1]) / 2.0 - radius);
    for y in (r[1].floor() as i32).max(oy)..(r[3].ceil() as i32).min(oy + oh as i32) {
        for x in (r[0].floor() as i32).max(ox)..(r[2].ceil() as i32).min(ox + ow as i32) {
            let (dx, dy) = ((x as f32 + 0.5 - cx).abs() - hx, (y as f32 + 0.5 - cy).abs() - hy);
            let away = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - radius;
            let j = (y - oy) as usize * ow + (x - ox) as usize;
            m[j] = m[j].max((0.5 - away).clamp(0.0, 1.0));
        }
    }
}

/// Lay out and rasterise one caption for a `w`×`h` frame, still.
pub fn render_caption(c: &Caption, style: &CaptionStyle, w: usize, h: usize) -> Option<Overlay> {
    render_caption_at(c, style, None, w, h)
}

/// Lay out and rasterise one caption for a `w`×`h` frame, `since` its start: its words are where the style's animation has
/// them then. Without a time it is still.
pub fn render_caption_at(c: &Caption, style: &CaptionStyle, since: Option<Tick>, w: usize, h: usize) -> Option<Overlay> {
    let block = block(c, style, w, h)?;
    let Block { ts, px, scale, lines, xs, widths, top, lh, pad_x, asc, desc } = &block;
    let (px, top, lh, pad_x, asc, desc) = (*px, *top, *lh, *pad_x, *asc, *desc);
    let animation = if since.is_some() { style.animation } else { CaptionAnimation::None };
    let outline = (style.outline * scale).clamp(0.0, MAX_OUTLINE_RADIUS);
    let moving = matches!(animation, CaptionAnimation::Bounce | CaptionAnimation::Pop);
    // words that grow and hop leave the still text's rectangle
    let room = if moving { (px * (MOST_LIFT + MOST_GROWTH) + widths.iter().copied().fold(0.0, f32::max) * MOST_GROWTH / 2.0).ceil() } else { 0.0 };
    let grow = outline.ceil() + 1.0;
    let [bx0, by0, bx1, by1] = block.bounds();
    let (bx0, by0) = ((bx0 - grow - room).floor(), (by0 - grow - room).floor());
    let (bx1, by1) = ((bx1 + grow + room).ceil(), (by1 + grow + room).ceil());
    // Text can be wider than the frame (an unbroken imported WebVTT word, for example). Raster
    // only the visible intersection; `draw` receives the original coordinates and clips into it.
    // The overlay's edges keep their own names: they used to shadow `left`/`top` above, and the
    // lines were then laid out from `top - grow`, which raised the text and the box by the outline
    // grow and left the bottom margin short by that much (#3363).
    let ov_left = bx0.clamp(0.0, w as f32);
    let ov_top = by0.clamp(0.0, h as f32);
    let ov_right = bx1.clamp(0.0, w as f32);
    let ov_bottom = by1.clamp(0.0, h as f32);
    if ov_right <= ov_left || ov_bottom <= ov_top {
        return None;
    }
    let (ox, oy) = (ov_left as i32, ov_top as i32);
    let (ow, oh) = ((ov_right - ov_left) as usize, (ov_bottom - ov_top) as usize);
    if ow.checked_mul(oh).is_none_or(|pixels| pixels > MAX_OVERLAY_PIXELS) {
        return None;
    }
    let animated = animation != CaptionAnimation::None;
    let mut cover = vec![0.0f32; ow * oh];
    // the words in the highlight colour, and the boxes under them
    let mut lit = if animated { vec![0.0f32; ow * oh] } else { Vec::new() };
    let mut boxes = if animation == CaptionAnimation::Box { vec![0.0f32; ow * oh] } else { Vec::new() };
    let mut bg = vec![0.0f32; ow * oh];
    let starts = if animated { c.word_starts() } else { Vec::new() };
    let now = since.unwrap_or(Tick::ZERO);
    // the word being said: the last whose turn has come
    let current = starts.partition_point(|t| *t <= now).checked_sub(1);
    let mut word = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let lt = top + lh * i as f32;
        if style.background && style.background_color[3] > 0 {
            let (x0, x1) = (xs[i] - pad_x, xs[i] + widths[i] + pad_x);
            let (y0, y1) = (lt, lt + lh);
            for y in (y0.floor() as i32).max(oy)..(y1.ceil() as i32).min(oy + oh as i32) {
                let fy = ((y as f32 + 1.0).min(y1) - (y as f32).max(y0)).clamp(0.0, 1.0);
                for x in (x0.floor() as i32).max(ox)..(x1.ceil() as i32).min(ox + ow as i32) {
                    let fx = ((x as f32 + 1.0).min(x1) - (x as f32).max(x0)).clamp(0.0, 1.0);
                    let j = (y - oy) as usize * ow + (x - ox) as usize;
                    bg[j] = (bg[j] + fx * fy).min(1.0);
                }
            }
        }
        let baseline = (lt + (lh - (asc + desc)) / 2.0 + asc).round();
        let draw = |text: &str, ts: &TextStyle, x: f32, y: f32, cover: &mut Vec<f32>| {
            let l = layout(text, ts, &ParagraphStyle::default());
            let mut m = kinema_film_text::Mask { w: ow, h: oh, a: std::mem::take(cover) };
            render::draw(&l, &render::at(x, y), &mut m, (ox, oy));
            *cover = m.a;
        };
        if !animated {
            draw(line, ts, xs[i], baseline, &mut cover);
            continue;
        }
        // each word where the whole line puts it, so nothing shifts when one is drawn apart
        let mut at = 0usize;
        for text in line.split_whitespace() {
            let Some(from) = line[at..].find(text).map(|n| at + n) else { break };
            at = from + text.len();
            let since = starts.get(word).map_or(0.0, |t| (now - *t).0 as f32 / TICKS_PER_SECOND as f32);
            let look = word_look(animation, since, current == Some(word));
            word += 1;
            if !look.shown {
                continue;
            }
            // measured to the word's end and back: a measure leaves out the space a line ends with
            let x1 = xs[i] + kinema_film_text::measure(&line[..at], ts);
            let x0 = x1 - kinema_film_text::measure(text, ts);
            if look.boxed {
                let (over, tall) = (px * 0.16, px * 0.1);
                fill_round(&mut boxes, (ow, oh), (ox, oy), [x0 - over, baseline - asc * 0.92 - tall, x1 + over, baseline + desc * 0.75 + tall], px * 0.22);
            }
            let target = if look.lit { &mut lit } else { &mut cover };
            if look.size == 1.0 {
                draw(text, ts, x0, baseline, target);
            } else {
                // a long word grows less, so it does not run into the ones beside it
                let size = look.size.min(1.0 + px * 0.34 / (x1 - x0).max(1.0));
                let big = TextStyle { size: px * size, ..ts.clone() };
                let middle = baseline - asc * 0.36;
                let x = (x0 + x1) / 2.0 - kinema_film_text::measure(text, &big) / 2.0;
                draw(text, &big, x, middle + asc * 0.36 * size - px * look.lift, target);
            }
        }
    }
    let stroke = if outline > 0.0 {
        if animated {
            let all: Vec<f32> = cover.iter().zip(&lit).map(|(a, b)| a.max(*b)).collect();
            dilate(&all, ow, oh, outline)
        } else {
            dilate(&cover, ow, oh, outline)
        }
    } else {
        Vec::new()
    };
    let (tc, bc, oc, hc) = (lin(style.color), lin(style.background_color), lin(style.outline_color), lin(style.highlight_color));
    let mut out = vec![0.0f32; ow * oh * 4];
    for j in 0..ow * oh {
        let mut p = [0.0f32; 4];
        let over = |p: &mut [f32; 4], c: [f32; 4], a: f32| {
            if a > 0.0 {
                for k in 0..4 {
                    p[k] = c[k] * a + p[k] * (1.0 - c[3] * a);
                }
            }
        };
        over(&mut p, bc, bg[j]);
        if !boxes.is_empty() {
            over(&mut p, hc, boxes[j]);
        }
        if !stroke.is_empty() {
            over(&mut p, oc, stroke[j]);
        }
        over(&mut p, tc, cover[j]);
        if animated {
            over(&mut p, hc, lit[j]);
        }
        out[j * 4..j * 4 + 4].copy_from_slice(&p);
    }
    Some(Overlay { x: ox, y: oy, w: ow, h: oh, px: out })
}

/// Upper bound on outline work for one caption: covered source pixels times disc offsets.
/// Typical captions stay far below it (1080p text with a 3 px outline is a few million); a
/// huge outline over a frame-sized block of text gets a thinner outline instead of stalling.
const MAX_OUTLINE_WORK: usize = 1 << 28;

/// The disc of radius `r`: `(dx, dy, weight)` with anti-aliased weights at the rim.
fn disc(r: f32) -> Vec<(i32, i32, f32)> {
    let ri = r.ceil() as i32;
    let mut offs = Vec::new();
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d <= r + 0.5 {
                offs.push((dx, dy, (r + 0.5 - d).clamp(0.0, 1.0)));
            }
        }
    }
    offs
}

/// Max-filter a coverage mask with a disc of radius `r`.
///
/// Only covered pixels contribute (the disc is symmetric, so spreading each covered pixel over
/// it gives the same maximum as gathering it at every output pixel), and the radius shrinks
/// until covered pixels times disc offsets fit [`MAX_OUTLINE_WORK`].
fn dilate(m: &[f32], w: usize, h: usize, r: f32) -> Vec<f32> {
    let covered = m.iter().filter(|&&v| v > 0.0).count();
    let mut r = r;
    let mut offs = disc(r);
    while r > 0.0 && covered.saturating_mul(offs.len()) > MAX_OUTLINE_WORK {
        r = (r - 1.0).max(0.0);
        offs = disc(r);
    }
    let mut out = vec![0.0f32; w * h];
    for sy in 0..h as i32 {
        for sx in 0..w as i32 {
            let v = m[sy as usize * w + sx as usize];
            if v <= 0.0 {
                continue;
            }
            for &(dx, dy, wgt) in &offs {
                let (x, y) = (sx + dx, sy + dy);
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    let o = &mut out[y as usize * w + x as usize];
                    *o = o.max(v * wgt);
                }
            }
        }
    }
    out
}

/// The overlay for a caption track at timeline time `t` (None when nothing shows).
pub fn track_overlay(track: &CaptionTrack, t: Tick, w: usize, h: usize) -> Option<Overlay> {
    if !track.enabled {
        return None;
    }
    let c = track.caption_at(t)?;
    render_caption_at(c, &track.style, Some(t - c.start), w, h)
}

/// Overlays of every visible caption track of a sequence at `t`, bottom track first.
pub fn sequence_overlays(seq: &Sequence, t: Tick, w: usize, h: usize) -> Vec<Overlay> {
    seq.caption_tracks.iter().rev().filter_map(|tr| track_overlay(tr, t, w, h)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinema_film_project::{CaptionFormat, ClipId, TrackId};

    fn cap(text: &str) -> Caption {
        Caption { id: ClipId(1), start: Tick(0), duration: Tick(100), text: text.into(), speaker: None, cue_id: None, words: None, settings: String::new() }
    }

    #[test]
    fn bottom_centre_with_box() {
        let st = CaptionStyle::default();
        let o = render_caption(&cap("Hello world"), &st, 1920, 1080).unwrap();
        // centred horizontally, in the lower part of the frame
        let cx = o.x as f32 + o.w as f32 / 2.0;
        assert!((cx - 960.0).abs() < 4.0, "centre {cx}");
        assert!(o.y > 800 && (o.y as usize + o.h) < 1080, "y {} h {}", o.y, o.h);
        // white text pixels exist and the box is dark translucent
        let mut white = 0;
        let mut boxy = 0;
        for p in o.px.chunks(4) {
            if p[3] > 0.99 && p[0] > 0.9 {
                white += 1;
            } else if p[3] > 0.7 && p[0] < 0.01 {
                boxy += 1;
            }
        }
        assert!(white > 500, "{white}");
        assert!(boxy > 1000, "{boxy}");
    }

    #[test]
    fn top_anchor_and_vtt_line() {
        let st = CaptionStyle { anchor: CaptionAnchor::Top, ..Default::default() };
        let o = render_caption(&cap("Top"), &st, 1280, 720).unwrap();
        assert!(o.y < 100);
        let mut c = cap("Line");
        c.settings = "line:50% align:start".into();
        let o = render_caption(&c, &CaptionStyle::default(), 1280, 720).unwrap();
        assert!((o.y - 360).abs() < 4, "{}", o.y);
        assert!(o.x < 120, "{}", o.x);
    }

    #[test]
    fn margin_is_a_fraction_of_frame_height() {
        // #1542: on a portrait sequence, a bottom-anchored caption with margin 0.31 sits with
        // its bottom edge 0.31 of the frame height above the bottom; the top anchor mirrors it.
        let st = CaptionStyle { anchor: CaptionAnchor::Bottom, margin: 0.31, size: 78.0, ..Default::default() };
        let o = render_caption(&cap("Hello world"), &st, 1080, 1920).unwrap();
        // the overlay pads the content by the outline grow (the default outline is 0, so by 1 px)
        let bottom = (o.y as usize + o.h) as f32;
        let expected = 1920.0 - 0.31 * 1920.0;
        assert!((bottom - expected).abs() <= 2.0, "bottom edge {bottom}, expected {expected}");
        let st = CaptionStyle { anchor: CaptionAnchor::Top, margin: 0.31, size: 78.0, ..Default::default() };
        let o = render_caption(&cap("Hello world"), &st, 1080, 1920).unwrap();
        assert!((o.y as f32 - 0.31 * 1920.0).abs() <= 2.0, "top edge {}, expected {}", o.y, 0.31 * 1920.0);
        // margin 0 and the 0.45 clamp stay inside the frame
        for margin in [0.0, 0.31, 0.45, 9.0] {
            let st = CaptionStyle { anchor: CaptionAnchor::Bottom, margin, size: 78.0, ..Default::default() };
            let o = render_caption(&cap("Hello world"), &st, 1080, 1920).unwrap();
            // the outline-grow padding plus ceil rounding may reach 2 px past the edge; the
            // composite clips it
            assert!(o.y >= 0 && o.y as usize + o.h <= 1922, "margin {margin}: y {} h {}", o.y, o.h);
        }
    }

    /// #3363: the box sits on the margin whatever the outline. The overlay's clipped edge used to
    /// shadow the computed `top`, so the lines were laid out from `top - grow` and both the text and
    /// the box rose by the outline grow. Both the text and the outline colour are transparent here,
    /// so the box is the only thing that paints and the lowest painted row is its bottom edge.
    #[test]
    fn the_box_sits_on_the_margin_whatever_the_outline() {
        for outline in [0.0f32, 2.0, 6.0] {
            let st = CaptionStyle {
                anchor: CaptionAnchor::Bottom,
                margin: 0.08,
                size: 54.0,
                outline,
                color: [255, 255, 255, 0],
                outline_color: [0, 0, 0, 0],
                background: true,
                background_color: [0, 0, 0, 255],
                ..Default::default()
            };
            let o = render_caption(&cap("Hello box"), &st, 960, 540).unwrap();
            let last = (0..o.h).rev().find(|&row| (0..o.w).any(|col| o.px[(row * o.w + col) * 4 + 3] > 0.0)).expect("the box is painted");
            let bottom = (o.y + last as i32) as f32 + 1.0;
            let want = 540.0 - 0.08 * 540.0;
            assert!((bottom - want).abs() <= 0.5, "outline {outline}: the box ends at {bottom}, the margin says {want}");
        }
    }

    #[test]
    fn a_frame_shorter_than_four_pixels_does_not_panic() {
        // The shared output-size contract allows heights from one pixel, but the font-size clamp
        // below used to take 4.0 and the frame height as its bounds and panic from one to three.
        for h in [1usize, 2, 3] {
            let o = render_caption(&cap("Short"), &CaptionStyle::default(), 1080, h);
            if let Some(o) = o {
                assert!(o.w <= 1080 && o.h <= h, "h {h}: {}x{}", o.w, o.h);
            }
        }
        // Four pixels is the shortest frame that keeps the four-pixel minimum, and it still renders.
        assert!(render_caption(&cap("Short"), &CaptionStyle::default(), 1080, 4).is_some());
    }

    #[test]
    fn wraps_and_composites() {
        let long = "word ".repeat(60);
        let o = render_caption(&cap(&long), &CaptionStyle::default(), 640, 360).unwrap();
        assert!(o.w <= 640 && o.h > 40, "{}x{}", o.w, o.h);
        let mut canvas = vec![0.0f32; 640 * 360 * 4];
        o.composite_onto(&mut canvas, 640, 360);
        assert!(canvas.chunks(4).any(|p| p[0] > 0.9));
    }

    #[test]
    fn overlay_is_clipped_to_the_frame_for_an_unbroken_word() {
        let o = render_caption(&cap(&"W".repeat(10_000)), &CaptionStyle::default(), 640, 360).unwrap();
        assert!(o.x >= 0 && o.y >= 0);
        assert!(o.w <= 640 && o.h <= 360, "{}x{}", o.w, o.h);
        assert!(o.w.checked_mul(o.h).unwrap() <= MAX_OVERLAY_PIXELS);
    }

    #[test]
    fn hostile_outline_is_bounded() {
        let st = CaptionStyle { outline: 1_000_000.0, ..Default::default() };
        let o = render_caption(&cap("Safe"), &st, 640, 360).unwrap();
        assert!(o.w <= 640 && o.h <= 360, "{}x{}", o.w, o.h);
    }

    /// The disc max-filter `dilate` used to be: every output pixel gathers every disc offset.
    fn reference_dilate(m: &[f32], w: usize, h: usize, r: f32) -> Vec<f32> {
        let offs = disc(r);
        let mut out = vec![0.0f32; w * h];
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let mut v = 0.0f32;
                for &(dx, dy, wgt) in &offs {
                    let (sx, sy) = (x + dx, y + dy);
                    if sx >= 0 && sy >= 0 && sx < w as i32 && sy < h as i32 {
                        v = v.max(m[sy as usize * w + sx as usize] * wgt);
                    }
                }
                out[y as usize * w + x as usize] = v;
            }
        }
        out
    }

    #[test]
    fn dilate_matches_the_gathering_max_filter() {
        let (w, h) = (37, 23);
        let m: Vec<f32> = (0..w * h).map(|i| if (i * 7919) % 11 < 3 { ((i % 5) as f32 + 1.0) / 5.0 } else { 0.0 }).collect();
        for r in [0.5, 1.0, 2.3, 4.0, 9.7] {
            assert_eq!(dilate(&m, w, h, r), reference_dilate(&m, w, h, r), "radius {r}");
        }
    }

    #[test]
    fn outline_work_is_bounded() {
        // A fully covered 4K-sized mask with the largest radius would be ~10^11 disc visits.
        let (w, h) = (3840, 2160);
        let m = vec![1.0f32; w * h];
        let started = std::time::Instant::now();
        let out = dilate(&m, w, h, MAX_OUTLINE_RADIUS);
        assert!(out.iter().all(|&v| v == 1.0));
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "{:?}", started.elapsed());
    }

    #[test]
    fn outline_work_reduces_radius_for_a_mixed_mask() {
        // 55,536 covered pixels times the r=64 disc exceeds the work cap, so the radius shrinks
        // to roughly 39: the hole's center (50 px from its edge) stays clear, its rim does not.
        let (w, h) = (256, 256);
        let mut m = vec![1.0f32; w * h];
        for y in 78..178 {
            for x in 78..178 {
                m[y * w + x] = 0.0;
            }
        }
        let out = dilate(&m, w, h, MAX_OUTLINE_RADIUS);
        assert_eq!(out[128 * w + 128], 0.0);
        assert!(out[128 * w + 108] > 0.0);
    }

    #[test]
    fn outline_draws_around_text() {
        let st = CaptionStyle { background: false, outline: 4.0, outline_color: [255, 0, 0, 255], ..Default::default() };
        let o = render_caption(&cap("O"), &st, 1920, 1080).unwrap();
        assert!(o.px.chunks(4).any(|p| p[0] > 0.9 && p[1] < 0.05 && p[3] > 0.9), "red outline pixels");
    }

    #[test]
    fn track_font_is_used() {
        // the style's font used to be ignored (always Inter)
        let inter = render_caption(&cap("Hello world"), &CaptionStyle::default(), 1920, 1080).unwrap();
        let serif = CaptionStyle { font: "Noto Serif".into(), ..Default::default() };
        let serif = render_caption(&cap("Hello world"), &serif, 1920, 1080).unwrap();
        assert_ne!((inter.w, &inter.px), (serif.w, &serif.px), "Noto Serif renders like Inter");
        let mono = CaptionStyle { font: "jetbrains mono".into(), ..Default::default() };
        let mono = render_caption(&cap("Hello world"), &mono, 1920, 1080).unwrap();
        assert_ne!((inter.w, &inter.px), (mono.w, &mono.px), "JetBrains Mono renders like Inter");
    }

    #[test]
    fn unknown_or_empty_font_falls_back_to_inter() {
        let inter = render_caption(&cap("Hello"), &CaptionStyle::default(), 1280, 720).unwrap();
        for font in ["", "  ", "No Such Font 123"] {
            let st = CaptionStyle { font: font.into(), ..Default::default() };
            assert_eq!(render_caption(&cap("Hello"), &st, 1280, 720), Some(inter.clone()), "font {font:?}");
        }
    }

    /// A second copy of `render_caption` with the SemiBold face inlined, so an edit to the real one
    /// that nobody mirrors breaks the identity test and has to be explained. It is not a stored
    /// golden: both copies are code, so a defect they share is invisible here, which is how #3363
    /// survived 240 cases. Mirrored for the caption box settings (#3354-#3358) and for the margin fix
    /// (#3363), each time with a note saying that the difference is intended.
    #[allow(clippy::needless_range_loop)]
    fn reference_render_caption(c: &Caption, style: &CaptionStyle, w: usize, h: usize) -> Option<Overlay> {
        if w == 0 || h == 0 {
            return None;
        }
        let scale = h as f32 / 1080.0;
        let px = (style.size.clamp(4.0, MAX_CAPTION_SIZE_1080) * scale).clamp(4.0f32.min(h as f32), h as f32);
        let max_w = w as f32 * 0.9;
        let family = if style.font.trim().is_empty() { kinema_film_text::fonts::DEFAULT_FAMILY } else { style.font.trim() };
        let ts = TextStyle { family: family.into(), style: "SemiBold".into(), size: px, ..Default::default() };
        let mut lines: Vec<String> = Vec::new();
        // (speaker names are metadata; like Premiere, they are not burned in)
        for l in c.plain_lines() {
            lines.extend(wrap(l.trim(), &ts, max_w));
        }
        lines.retain(|l| !l.is_empty());
        if lines.is_empty() {
            return None;
        }
        let vm = kinema_film_text::fonts::face(kinema_film_text::resolve(&ts.family, &ts.style).face).metrics(px);
        let (asc, desc) = (vm.ascent, vm.descent);
        let lh = px * style.line_spacing.clamp(0.8, 4.0);
        let pad_x = (px * 0.3).round();
        let block_h = lh * lines.len() as f32;
        let (line_override, align_override) = vtt_overrides(&c.settings);
        let align = align_override.unwrap_or(style.align);
        let margin = style.margin.clamp(0.0, 0.45) * h as f32;
        let top = match (line_override, style.anchor) {
            (Some(f), _) => (f * h as f32).min(h as f32 - block_h),
            (None, CaptionAnchor::Top) => margin,
            (None, CaptionAnchor::Middle) => (h as f32 - block_h) / 2.0,
            (None, CaptionAnchor::Bottom) => h as f32 - margin - block_h,
        }
        .max(0.0)
        .round();
        let side = w as f32 * 0.05;
        let widths: Vec<f32> = lines.iter().map(|l| kinema_film_text::measure(l, &ts)).collect();
        let xs: Vec<f32> = widths
            .iter()
            .map(|&lw| match align {
                CaptionAlign::Left => side + pad_x,
                CaptionAlign::Right => w as f32 - side - pad_x - lw,
                CaptionAlign::Center => (w as f32 - lw) / 2.0,
            })
            .collect();
        let outline = (style.outline * scale).clamp(0.0, MAX_OUTLINE_RADIUS);
        let grow = outline.ceil() + 1.0;
        let bx0 = xs.iter().zip(&widths).map(|(x, _)| x - pad_x - grow).fold(f32::MAX, f32::min).floor();
        let bx1 = xs.iter().zip(&widths).map(|(x, lw)| x + lw + pad_x + grow).fold(f32::MIN, f32::max).ceil();
        let by0 = (top - grow).floor();
        let by1 = (top + block_h + grow).ceil();
        // Text can be wider than the frame (an unbroken imported WebVTT word, for example). Raster
        // only the visible intersection; `draw` receives the original coordinates and clips into it.
        // Mirrored at #3363: the lines used to be laid out from this shadowed `top`, which raised
        // the text and the box by the outline grow. That shift is the intended change of that fix,
        // and this copy is here so the next edit to `render_caption` has to say so out loud.
        let ov_left = bx0.clamp(0.0, w as f32);
        let ov_top = by0.clamp(0.0, h as f32);
        let ov_right = bx1.clamp(0.0, w as f32);
        let ov_bottom = by1.clamp(0.0, h as f32);
        if ov_right <= ov_left || ov_bottom <= ov_top {
            return None;
        }
        let (ox, oy) = (ov_left as i32, ov_top as i32);
        let (ow, oh) = ((ov_right - ov_left) as usize, (ov_bottom - ov_top) as usize);
        if ow.checked_mul(oh).is_none_or(|pixels| pixels > MAX_OVERLAY_PIXELS) {
            return None;
        }
        let mut cover = vec![0.0f32; ow * oh];
        let mut bg = vec![0.0f32; ow * oh];
        for (i, line) in lines.iter().enumerate() {
            let lt = top + lh * i as f32;
            if style.background && style.background_color[3] > 0 {
                let (x0, x1) = (xs[i] - pad_x, xs[i] + widths[i] + pad_x);
                let (y0, y1) = (lt, lt + lh);
                for y in (y0.floor() as i32).max(oy)..(y1.ceil() as i32).min(oy + oh as i32) {
                    let fy = ((y as f32 + 1.0).min(y1) - (y as f32).max(y0)).clamp(0.0, 1.0);
                    for x in (x0.floor() as i32).max(ox)..(x1.ceil() as i32).min(ox + ow as i32) {
                        let fx = ((x as f32 + 1.0).min(x1) - (x as f32).max(x0)).clamp(0.0, 1.0);
                        let j = (y - oy) as usize * ow + (x - ox) as usize;
                        bg[j] = (bg[j] + fx * fy).min(1.0);
                    }
                }
            }
            let baseline = lt + (lh - (asc + desc)) / 2.0 + asc;
            let l = layout(line, &ts, &ParagraphStyle::default());
            let mut m = kinema_film_text::Mask { w: ow, h: oh, a: std::mem::take(&mut cover) };
            render::draw(&l, &render::at(xs[i], baseline.round()), &mut m, (ox, oy));
            cover = m.a;
        }
        let stroke = if outline > 0.0 { dilate(&cover, ow, oh, outline) } else { Vec::new() };
        let (tc, bc, oc) = (lin(style.color), lin(style.background_color), lin(style.outline_color));
        let mut out = vec![0.0f32; ow * oh * 4];
        for j in 0..ow * oh {
            let mut p = [0.0f32; 4];
            let over = |p: &mut [f32; 4], c: [f32; 4], a: f32| {
                if a > 0.0 {
                    for k in 0..4 {
                        p[k] = c[k] * a + p[k] * (1.0 - c[3] * a);
                    }
                }
            };
            over(&mut p, bc, bg[j]);
            if !stroke.is_empty() {
                over(&mut p, oc, stroke[j]);
            }
            over(&mut p, tc, cover[j]);
            out[j * 4..j * 4 + 4].copy_from_slice(&p);
        }
        Some(Overlay { x: ox, y: oy, w: ow, h: oh, px: out })
    }

    /// Styles and captions existing projects use, at the frame sizes they are drawn at.
    fn reference_cases() -> Vec<(Caption, CaptionStyle, usize, usize)> {
        let (long, unbroken) = ("word ".repeat(40), "x".repeat(300));
        let texts = ["Hello world", "Two\nlines here", long.as_str(), unbroken.as_str(), "<i>Styled</i> &amp; done"];
        let styles = [
            CaptionStyle::default(),
            CaptionStyle { anchor: CaptionAnchor::Top, align: CaptionAlign::Left, size: 40.0, ..Default::default() },
            CaptionStyle { anchor: CaptionAnchor::Middle, align: CaptionAlign::Right, line_spacing: 1.6, ..Default::default() },
            CaptionStyle { outline: 3.0, background_color: [20, 40, 200, 128], margin: 0.31, ..Default::default() },
            CaptionStyle { background: false, font: "Noto Serif".into(), ..Default::default() },
            CaptionStyle { size: 200.0, margin: 0.0, anchor: CaptionAnchor::Top, ..Default::default() },
        ];
        let mut out = Vec::new();
        for (w, h) in [(1920, 1080), (1280, 720), (1080, 1920), (640, 360)] {
            for st in &styles {
                for t in texts {
                    let mut c = cap(t);
                    out.push((c.clone(), st.clone(), w, h));
                    c.settings = "line:30% align:end".into();
                    out.push((c, st.clone(), w, h));
                }
            }
        }
        out
    }

    #[test]
    fn default_style_renders_like_the_reference() {
        for (c, st, w, h) in reference_cases() {
            assert_eq!(render_caption(&c, &st, w, h), reference_render_caption(&c, &st, w, h), "{:?} {w}x{h} {st:?}", c.text);
        }
    }

    #[test]
    fn font_style_is_used() {
        // two styles of one family differ; an empty style is the default SemiBold
        let semi = render_caption(&cap("Hello world"), &CaptionStyle::default(), 1920, 1080).unwrap();
        for style in ["Regular", "Bold"] {
            let st = CaptionStyle { font_style: style.into(), ..Default::default() };
            let o = render_caption(&cap("Hello world"), &st, 1920, 1080).unwrap();
            assert_ne!((o.w, &o.px), (semi.w, &semi.px), "{style} renders like SemiBold");
        }
        let empty = CaptionStyle { font_style: " ".into(), ..Default::default() };
        assert_eq!(render_caption(&cap("Hello world"), &empty, 1920, 1080), Some(semi.clone()));
        // a style the family lacks falls back to the nearest weight, like graphic text
        let missing = CaptionStyle { font_style: "No Such Style".into(), ..Default::default() };
        assert!(render_caption(&cap("Hello world"), &missing, 1920, 1080).is_some());
    }

    #[test]
    fn hidden_track_draws_nothing() {
        let mut t = CaptionTrack::new(TrackId(1), "S".into(), CaptionFormat::Subtitle);
        t.captions.push(cap("x"));
        assert!(track_overlay(&t, Tick(5), 100, 100).is_some());
        t.enabled = false;
        assert!(track_overlay(&t, Tick(5), 100, 100).is_none());
    }

    fn at(s: f64) -> Option<Tick> {
        Some(Tick::from_seconds_f64(s))
    }

    /// Three words over three seconds, said at 0, 1 and 2 s.
    fn spoken(animation: CaptionAnimation) -> (Caption, CaptionStyle) {
        let mut c = cap("one two three");
        c.duration = Tick::from_seconds_f64(3.0);
        c.words = Some(kinema_film_project::CaptionWords { duration: c.duration, starts: [0.0, 1.0, 2.0].map(Tick::from_seconds_f64).to_vec() });
        (c, CaptionStyle { background: false, animation, highlight_color: [255, 0, 0, 255], ..Default::default() })
    }

    /// The x range of the pixels of `o` that `pick` takes, in the frame.
    fn span(o: &Overlay, pick: impl Fn(&[f32]) -> bool) -> Option<(i32, i32)> {
        let xs = (0..o.w * o.h).filter(|j| pick(&o.px[j * 4..j * 4 + 4])).map(|j| o.x + (j % o.w) as i32);
        xs.fold(None, |r, x| Some(r.map_or((x, x), |(a, b): (i32, i32)| (a.min(x), b.max(x)))))
    }

    fn red(p: &[f32]) -> bool {
        p[3] > 0.9 && p[0] > 0.8 && p[1] < 0.1
    }

    fn white(p: &[f32]) -> bool {
        p[3] > 0.9 && p[1] > 0.8
    }

    #[test]
    fn the_word_being_said_is_highlighted_in_its_place() {
        let (c, st) = spoken(CaptionAnimation::Highlight);
        let mut last = 0;
        for s in [0.5, 1.5, 2.5] {
            let o = render_caption_at(&c, &st, at(s), 1920, 1080).unwrap();
            let (a, b) = span(&o, red).expect("a word is lit");
            assert!(a > last && b - a < 250, "at {s} s: {a}..{b}");
            last = b;
        }
        // the letters stand where the still caption has them
        let (still, lit) = (render_caption(&c, &st, 1920, 1080).unwrap(), render_caption_at(&c, &st, at(0.5), 1920, 1080).unwrap());
        assert_eq!((still.x, still.y, still.w, still.h), (lit.x, lit.y, lit.w, lit.h));
        let moved = still.px.chunks(4).zip(lit.px.chunks(4)).filter(|(a, b)| (a[3] - b[3]).abs() > 0.5).count();
        assert!(moved < 60, "{moved} pixels moved");
    }

    #[test]
    fn karaoke_keeps_its_colour_and_pop_waits_for_the_words() {
        let (c, st) = spoken(CaptionAnimation::Karaoke);
        let width = |s: f64| span(&render_caption_at(&c, &st, at(s), 1920, 1080).unwrap(), red).map_or(0, |(a, b)| b - a);
        assert!(width(0.5) < width(1.5) && width(1.5) < width(2.5));
        let (c, st) = spoken(CaptionAnimation::Pop);
        let width = |s: f64| span(&render_caption_at(&c, &st, at(s), 1920, 1080).unwrap(), white).map_or(0, |(a, b)| b - a);
        assert!(width(0.9) < width(1.9) && width(1.9) < width(2.9));
        // at rest, the last word is as large as in the still caption
        assert_eq!(width(2.9), span(&render_caption(&c, &st, 1920, 1080).unwrap(), white).map_or(0, |(a, b)| b - a));
    }

    #[test]
    fn moving_words_stay_inside_their_overlay() {
        for animation in [CaptionAnimation::Bounce, CaptionAnimation::Pop, CaptionAnimation::Box] {
            let (c, mut st) = spoken(animation);
            st.outline = 6.0;
            for i in 0..60 {
                let o = render_caption_at(&c, &st, at(f64::from(i) * 0.05), 1280, 720).unwrap();
                let clear = |x: usize, y: usize| o.px[(y * o.w + x) * 4 + 3] == 0.0;
                assert!((0..o.w).all(|x| clear(x, 0) && clear(x, o.h - 1)) && (0..o.h).all(|y| clear(0, y) && clear(o.w - 1, y)), "{animation:?} {i}");
            }
        }
        let looks = [CaptionAnimation::Pop, CaptionAnimation::Bounce].into_iter().flat_map(|a| (0..=100).map(move |i| word_look(a, i as f32 / 100.0, true)));
        assert!(looks.into_iter().all(|l| l.size <= 1.0 + MOST_GROWTH && l.lift <= MOST_LIFT));
    }

    #[test]
    fn words_without_times_share_the_caption_by_their_lengths() {
        let mut c = cap("a bbbbbbbbb");
        c.duration = Tick(1200);
        assert_eq!(c.word_starts(), [Tick(0), Tick(200)]);
        // times for another duration or another text are left behind
        c.words = Some(kinema_film_project::CaptionWords { duration: Tick(1200), starts: vec![Tick(0), Tick(900)] });
        assert_eq!(c.word_starts(), [Tick(0), Tick(900)]);
        c.duration = Tick(600);
        assert_eq!(c.word_starts(), [Tick(0), Tick(100)]);
    }

    #[test]
    fn a_dragged_caption_stands_around_its_place() {
        let st = CaptionStyle { position: Some([0.25, 0.3]), ..Default::default() };
        let [l, t, r, b] = caption_bounds(&cap("Hello world"), &st, 1920, 1080).unwrap();
        assert!(((l + r) / 2.0 - 480.0).abs() < 1.5 && ((t + b) / 2.0 - 324.0).abs() < 1.5, "{l} {t} {r} {b}");
        // and never leaves the frame at the top or the bottom
        let st = CaptionStyle { position: Some([0.5, 1.0]), ..Default::default() };
        assert!(caption_bounds(&cap("Hello world"), &st, 1920, 1080).unwrap()[3] <= 1081.0);
    }
}
