//! Ready-made animations of a graphic clip: how its text and shapes come in and go out, as a
//! whole, word by word or letter by letter, and how each word looks while it is said (a caption
//! turned into a graphic keeps its animation).
//!
//! They are settings of the clip, not keyframes: moving, resizing or retyping the text leaves
//! them alone, and the way out stays at the clip's end however it is trimmed.

use kinema_film_time::Tick;
use serde::{Deserialize, Serialize};

use crate::caption::{CaptionAnimation, CaptionWords};

/// A way to come in; going out plays it backwards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextMove {
    #[default]
    None,
    Fade,
    /// Up into place; out through the top.
    Rise,
    /// Down into place; out through the bottom.
    Drop,
    /// In from the left; out to the left.
    Left,
    /// In from the right; out to the right.
    Right,
    Zoom,
    /// From nothing, a little past its size and back.
    Pop,
    /// Falls and bounces.
    Bounce,
    /// One letter after the other, with no movement.
    Typewriter,
}

impl TextMove {
    pub const ALL: [TextMove; 10] = [
        TextMove::None,
        TextMove::Fade,
        TextMove::Rise,
        TextMove::Drop,
        TextMove::Left,
        TextMove::Right,
        TextMove::Zoom,
        TextMove::Pop,
        TextMove::Bounce,
        TextMove::Typewriter,
    ];
    /// The name commands and projects use.
    pub fn id(self) -> &'static str {
        match self {
            TextMove::None => "none",
            TextMove::Fade => "fade",
            TextMove::Rise => "rise",
            TextMove::Drop => "drop",
            TextMove::Left => "left",
            TextMove::Right => "right",
            TextMove::Zoom => "zoom",
            TextMove::Pop => "pop",
            TextMove::Bounce => "bounce",
            TextMove::Typewriter => "typewriter",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TextMove::None => "None",
            TextMove::Fade => "Fade",
            TextMove::Rise => "Rise",
            TextMove::Drop => "Drop",
            TextMove::Left => "From the Left",
            TextMove::Right => "From the Right",
            TextMove::Zoom => "Zoom",
            TextMove::Pop => "Pop",
            TextMove::Bounce => "Bounce",
            TextMove::Typewriter => "Typewriter",
        }
    }
    pub fn from_id(id: &str) -> Option<TextMove> {
        TextMove::ALL.into_iter().find(|m| m.id().eq_ignore_ascii_case(id))
    }

    /// Where a part is at `q` of its way in (0 = out, 1 = in place). Distances are in text heights,
    /// x to the right and y down.
    pub fn pose(self, q: f64) -> Pose {
        let q = q.clamp(0.0, 1.0);
        if q >= 1.0 {
            return Pose::IN_PLACE;
        }
        let eased = 1.0 - (1.0 - q).powi(3);
        let away = 1.0 - eased;
        let quick = |k: f64| (q * k).min(1.0);
        let still = Pose { opacity: 1.0, ..Pose::IN_PLACE };
        match self {
            TextMove::None => Pose::IN_PLACE,
            TextMove::Fade => Pose { opacity: q, ..still },
            TextMove::Rise => Pose { y: away, opacity: quick(1.6), ..still },
            TextMove::Drop => Pose { y: -away, opacity: quick(1.6), ..still },
            TextMove::Left => Pose { x: -2.0 * away, opacity: quick(1.6), ..still },
            TextMove::Right => Pose { x: 2.0 * away, opacity: quick(1.6), ..still },
            TextMove::Zoom => Pose { scale: 0.4 + 0.6 * eased, opacity: quick(1.6), ..still },
            TextMove::Pop => {
                let u = q - 1.0;
                Pose { scale: (1.0 + 2.7 * u.powi(3) + 1.7 * u.powi(2)).max(0.02), opacity: quick(5.0), ..still }
            }
            TextMove::Bounce => Pose { y: -1.6 * (1.0 - bounce(q)), opacity: quick(6.0), ..still },
            TextMove::Typewriter => Pose { opacity: if q > 0.0 { 1.0 } else { 0.0 }, ..still },
        }
    }
}

/// A fall that bounces three times, 0 to 1.
fn bounce(q: f64) -> f64 {
    const K: f64 = 7.5625;
    let d = 2.75;
    if q < 1.0 / d {
        K * q * q
    } else if q < 2.0 / d {
        K * (q - 1.5 / d).powi(2) + 0.75
    } else if q < 2.5 / d {
        K * (q - 2.25 / d).powi(2) + 0.9375
    } else {
        K * (q - 2.625 / d).powi(2) + 0.984_375
    }
}

/// Where a part of the text is drawn, from its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub opacity: f64,
}

impl Pose {
    pub const IN_PLACE: Pose = Pose { x: 0.0, y: 0.0, scale: 1.0, opacity: 1.0 };

    /// Both at once (on the way in and out in a very short clip).
    pub fn and(self, o: Pose) -> Pose {
        Pose { x: self.x + o.x, y: self.y + o.y, scale: self.scale * o.scale, opacity: self.opacity * o.opacity }
    }
}

/// What moves on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextUnit {
    #[default]
    Whole,
    Word,
    Letter,
}

impl TextUnit {
    pub const ALL: [TextUnit; 3] = [TextUnit::Whole, TextUnit::Word, TextUnit::Letter];
    pub fn id(self) -> &'static str {
        match self {
            TextUnit::Whole => "whole",
            TextUnit::Word => "word",
            TextUnit::Letter => "letter",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TextUnit::Whole => "All Together",
            TextUnit::Word => "Word by Word",
            TextUnit::Letter => "Letter by Letter",
        }
    }
    pub fn from_id(id: &str) -> Option<TextUnit> {
        TextUnit::ALL.into_iter().find(|u| u.id().eq_ignore_ascii_case(id))
    }
}

/// How each word looks while it is said: what a caption with an animation leaves in its graphic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaidWords {
    pub look: CaptionAnimation,
    /// sRGB, straight alpha.
    pub highlight: [u8; 4],
    pub words: CaptionWords,
}

/// The animation of a graphic clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextAnimation {
    pub enter: TextMove,
    pub exit: TextMove,
    /// How long the way in and the way out take, together for all the parts.
    pub enter_time: Tick,
    pub exit_time: Tick,
    pub by: TextUnit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<SaidWords>,
}

impl Default for TextAnimation {
    fn default() -> Self {
        TextAnimation {
            enter: TextMove::None,
            exit: TextMove::None,
            enter_time: Tick::from_seconds_f64(0.6),
            exit_time: Tick::from_seconds_f64(0.4),
            by: TextUnit::Whole,
            said: None,
        }
    }
}

/// How much of a part's own time passes before the next one starts.
const STAGGER: f64 = 0.35;

impl TextAnimation {
    pub fn is_still(&self) -> bool {
        self.enter == TextMove::None && self.exit == TextMove::None && self.said.as_ref().is_none_or(|s| s.look == CaptionAnimation::None)
    }

    /// The parts the text is taken apart in: a typewriter always writes letters.
    pub fn unit(&self) -> TextUnit {
        if self.enter == TextMove::Typewriter || self.exit == TextMove::Typewriter { TextUnit::Letter } else { self.by }
    }

    /// Where part `i` of `n` is at `u` from the clip's start, in a clip `d` long.
    pub fn pose(&self, i: usize, n: usize, u: Tick, d: Tick) -> Pose {
        // a clip shorter than both keeps their proportion
        let (enter, exit) = (if self.enter == TextMove::None { 0 } else { self.enter_time.0.max(0) }, if self.exit == TextMove::None { 0 } else { self.exit_time.0.max(0) });
        let fit = (d.0.max(1) as f64 / (enter + exit).max(1) as f64).min(1.0);
        let (enter, exit) = (enter as f64 * fit, exit as f64 * fit);
        let mut pose = Pose::IN_PLACE;
        if (u.0 as f64) < enter {
            pose = self.enter.pose(part(self.enter, i, n, u.0.max(0) as f64 / enter));
        }
        let left = (d.0 - u.0) as f64;
        if left < exit {
            let mut out = self.exit.pose(1.0 - part(self.exit, i, n, 1.0 - left.max(0.0) / exit));
            // up and out, down and out: on through, not back where it came from
            if matches!(self.exit, TextMove::Rise | TextMove::Drop) {
                out.y = -out.y;
            }
            pose = pose.and(out);
        }
        pose
    }
}

/// How far part `i` of `n` is when all of them together are at `p`.
fn part(m: TextMove, i: usize, n: usize, p: f64) -> f64 {
    let n = n.max(1) as f64;
    let i = i as f64;
    if m == TextMove::Typewriter {
        // the first letter is there from the first frame
        return if p * n >= i { 1.0 } else { 0.0 };
    }
    let own = 1.0 / (1.0 + (n - 1.0) * STAGGER);
    ((p - i * own * STAGGER) / own).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sec(s: f64) -> Tick {
        Tick::from_seconds_f64(s)
    }

    #[test]
    fn every_move_ends_in_place_and_starts_out_of_sight() {
        for m in TextMove::ALL {
            assert_eq!(m.pose(1.0), Pose::IN_PLACE, "{m:?}");
            assert!(m == TextMove::None || m.pose(0.0).opacity < 1e-9, "{m:?}");
            assert_eq!(TextMove::from_id(m.id()), Some(m));
        }
    }

    #[test]
    fn letters_come_one_after_the_other_and_all_arrive() {
        let a = TextAnimation { enter: TextMove::Rise, by: TextUnit::Letter, enter_time: sec(1.0), ..Default::default() };
        let d = sec(4.0);
        let at = |i, s| a.pose(i, 5, sec(s), d);
        assert!(at(0, 0.2).opacity > at(4, 0.2).opacity);
        assert_eq!(at(4, 0.2).opacity, 0.0);
        assert!((0..5).all(|i| at(i, 1.0) == Pose::IN_PLACE && at(i, 3.9) == Pose::IN_PLACE));
    }

    #[test]
    fn the_way_out_stays_at_the_end_of_a_trimmed_clip() {
        let a = TextAnimation { exit: TextMove::Rise, exit_time: sec(0.5), ..Default::default() };
        for d in [sec(2.0), sec(9.0)] {
            assert_eq!(a.pose(0, 1, d - sec(0.6), d), Pose::IN_PLACE);
            let p = a.pose(0, 1, d - sec(0.1), d);
            assert!(p.y < 0.0 && p.opacity < 1.0, "up and out: {p:?}");
        }
    }

    #[test]
    fn a_typewriter_writes_from_the_first_frame() {
        let a = TextAnimation { enter: TextMove::Typewriter, enter_time: sec(1.0), ..Default::default() };
        assert_eq!(a.unit(), TextUnit::Letter);
        let shown = |s: f64| (0..10).filter(|i| a.pose(*i, 10, sec(s), sec(5.0)).opacity > 0.0).count();
        assert_eq!((shown(0.0), shown(0.5), shown(1.0)), (1, 6, 10));
    }
}
