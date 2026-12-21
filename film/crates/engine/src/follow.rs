//! Follow (`clip.follow`): the camera zooms in on something clicked in a video clip (the mouse pointer, a face, a hand,
//! an avatar) and keeps it in the frame for a while.
//!
//! The clicked patch is searched for in every frame by its look (weighted normalized cross-correlation), not by the
//! motion around it: a pointer over a still screen covers so little of its surroundings that motion tracking would
//! follow the screen. The path found is smoothed, and written as ordinary Motion Position and Scale keyframes, one
//! undo step, so it can be edited like any other animation.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use kinema_film_geom::{Rect, Vec2};
use kinema_film_project::{ClipId, Interpolation, ItemId, Keyframe, ParamValue, TrackItem};
use kinema_film_render::track::Gray;
use kinema_film_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, bad, bool_p, clip_p, f64_p, has_seq, str_p, time_p};
use crate::{EngineError, Result, Session};

const ID: &str = "clip.follow";
/// Width of the frames searched, when the patch keeps enough pixels at it.
const WORK_WIDTH: f64 = 960.0;
/// The least pixels the patch's radius gets in a searched frame, unless the media itself has fewer.
const MIN_RADIUS: f64 = 11.0;
/// The most pixels it gets: a bigger patch is no easier to find, only slower.
const MAX_RADIUS: f64 = 24.0;
/// A match below this is no match: the target is hidden or gone.
const FOUND: f32 = 0.55;
/// A match this good refreshes the recent look of the target (a face that turns, a mouth that opens).
const REFRESH: f32 = 0.8;
/// How far, in sequence pixels, the thinned keyframes may leave the smooth path.
const TOLERANCE: f64 = 0.4;

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: ID,
        label: "Follow with Camera",
        menu: &[],
        shortcut: None,
        params: r#"{"clip":id?,"point":[x,y] (clip pixels),"target":"object"|"pointer"?,"radius":px?,"time":ticks?,"length":seconds?=4,"zoom":pct?=200,"smooth":seconds?=0.35,"ease":seconds?=0.6,"wait":bool?}"#,
        enabled: has_seq,
        run: follow,
        journal: true,
        named: crate::commands::NamedKeys::NONE,
    }]
}

// ------------------------------------------------------------------ finding the patch

/// The look of a square patch: its luma, zero mean and unit length under weights that favour its middle.
#[derive(Clone)]
struct Patch {
    r: i32,
    /// weight, weight × normalized luma; row by row
    cells: Vec<(f32, f32)>,
}

impl Patch {
    /// The patch of radius `r` around `at`; `None` where the picture is flat and nothing could be recognised.
    fn cut(g: &Gray, at: Vec2, r: i32) -> Option<Patch> {
        let sigma = r as f32 * 0.6;
        let mut cells = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
        for y in -r..=r {
            for x in -r..=r {
                let weight = (-((x * x + y * y) as f32) / (2.0 * sigma * sigma)).exp();
                cells.push((weight, g.sample(at.x as f32 + x as f32, at.y as f32 + y as f32)));
            }
        }
        let total: f32 = cells.iter().map(|c| c.0).sum();
        let mean = cells.iter().map(|c| c.0 * c.1).sum::<f32>() / total;
        let var = cells.iter().map(|c| c.0 * (c.1 - mean).powi(2)).sum::<f32>() / total;
        if var < 1e-5 {
            return None;
        }
        let dev = var.sqrt();
        for c in &mut cells {
            c.0 /= total;
            c.1 = c.0 * (c.1 - mean) / dev;
        }
        Some(Patch { r, cells })
    }

    /// How much the picture around the pixel (`x`, `y`) looks like the patch: 1 the same, 0 nothing alike. `step` skips
    /// cells for speed.
    fn score(&self, g: &Gray, x: i32, y: i32, step: usize) -> f32 {
        let side = (2 * self.r + 1) as usize;
        let (w, h) = (g.w as i32, g.h as i32);
        let (mut sum, mut mean, mut square, mut cov) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for row in (0..side).step_by(step) {
            let line = (y - self.r + row as i32).clamp(0, h - 1) as usize * g.w;
            for col in (0..side).step_by(step) {
                let v = g.px[line + (x - self.r + col as i32).clamp(0, w - 1) as usize];
                let (weight, t) = self.cells[row * side + col];
                sum += weight;
                mean += weight * v;
                square += weight * v * v;
                cov += t * v;
            }
        }
        let mean = mean / sum;
        let var = square / sum - mean * mean;
        if var < 1e-5 { 0.0 } else { cov / sum / var.sqrt() }
    }

    /// The best place for the patch within `reach` of `near`, to a fraction of a pixel, with its score.
    fn find(&self, g: &Gray, near: Vec2, reach: i32, stride: usize) -> Option<(Vec2, f32)> {
        let (cx, cy) = (near.x.round() as i32, near.y.round() as i32);
        let (x0, x1) = ((cx - reach).max(0), (cx + reach).min(g.w as i32 - 1));
        let (y0, y1) = ((cy - reach).max(0), (cy + reach).min(g.h as i32 - 1));
        if x0 > x1 || y0 > y1 {
            return None;
        }
        // of two places that look alike, the nearer one
        let far = |x: i32, y: i32| 0.08 * ((((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt() / reach.max(1) as f32);
        let rows: Vec<i32> = (y0..=y1).step_by(stride).collect();
        let mut tops: Vec<(f32, i32, i32)> = rows
            .iter()
            .filter_map(|&y| (x0..=x1).step_by(stride).map(|x| (self.score(g, x, y, 2) - far(x, y), x, y)).max_by(|a, b| a.0.total_cmp(&b.0)))
            .collect();
        tops.sort_by(|a, b| b.0.total_cmp(&a.0));
        tops.truncate(8);
        let around = stride as i32;
        let (_, x, y) = tops
            .iter()
            .flat_map(|&(_, x, y)| (-around..=around).flat_map(move |dy| (-around..=around).map(move |dx| (x + dx, y + dy))))
            .map(|(x, y)| (self.score(g, x, y, 1) - far(x, y), x, y))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        let s = |dx, dy| self.score(g, x + dx, y + dy, 1);
        let best = s(0, 0);
        // the top of the parabola through the scores on both sides
        let top = |a: f32, b: f32| {
            let bend = a + b - 2.0 * best;
            if bend < -1e-6 { f64::from(((a - b) / (2.0 * bend)).clamp(-0.5, 0.5)) } else { 0.0 }
        };
        Some((Vec2::new(f64::from(x) + top(s(-1, 0), s(1, 0)), f64::from(y) + top(s(0, -1), s(0, 1))), best))
    }
}

/// Follows a patch from frame to frame.
struct Finder {
    first: Patch,
    recent: Patch,
    at: Vec2,
}

impl Finder {
    fn new(g: &Gray, at: Vec2, r: i32) -> Option<Finder> {
        let first = Patch::cut(g, at, r)?;
        Some(Finder { recent: first.clone(), first, at })
    }

    /// Where the target is in the next frame `g`; `None` when it cannot be seen there.
    fn next(&mut self, g: &Gray) -> Option<Vec2> {
        let near = (g.w as i32 / 12).max(self.first.r * 2);
        let look = |f: &Finder, reach: i32, stride: usize| {
            // the look it was clicked with is trusted a little more, so the target does not drift away
            let a = f.first.find(g, f.at, reach, stride).map(|(p, s)| (p, s, s + 0.05));
            let b = f.recent.find(g, f.at, reach, stride).map(|(p, s)| (p, s, s));
            a.into_iter().chain(b).max_by(|a, b| a.2.total_cmp(&b.2)).filter(|m| m.1 >= FOUND)
        };
        // near where it was, else (a flick of the mouse, a cut back) anywhere
        let (at, score, _) = look(self, near, 1).or_else(|| look(self, g.w.max(g.h) as i32, 2).filter(|m| m.1 >= REFRESH))?;
        self.at = at;
        if score >= REFRESH
            && let Some(p) = Patch::cut(g, at, self.first.r)
        {
            self.recent = p;
        }
        Some(at)
    }
}

// ------------------------------------------------------------------ the camera

/// One frame of the camera: media time, Position and Scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    time: Tick,
    pos: Vec2,
    scale: f64,
}

/// `points` with the gaps of `None` bridged straight and the ends held. `None` when there is no point at all.
fn bridged(points: &[Option<Vec2>]) -> Option<Vec<Vec2>> {
    let known: Vec<(usize, Vec2)> = points.iter().enumerate().filter_map(|(i, p)| p.map(|p| (i, p))).collect();
    let (first, last) = (known.first()?, known.last()?);
    Some(
        (0..points.len())
            .map(|i| match known.partition_point(|k| k.0 <= i) {
                0 => first.1,
                n if n == known.len() => last.1,
                n => {
                    let (a, b) = (known[n - 1], known[n]);
                    a.1.lerp(b.1, (i - a.0) as f64 / (b.0 - a.0) as f64)
                }
            })
            .collect(),
    )
}

/// `points` through a Gaussian of `sigma` frames.
fn smoothed(points: &[Vec2], sigma: f64) -> Vec<Vec2> {
    if sigma < 0.1 {
        return points.to_vec();
    }
    let reach = (sigma * 3.0).ceil() as i64;
    let last = points.len() as i64 - 1;
    (0..=last)
        .map(|i| {
            let (mut sum, mut total) = (Vec2::ZERO, 0.0);
            for d in -reach..=reach {
                let weight = (-((d * d) as f64) / (2.0 * sigma * sigma)).exp();
                sum = sum + points[(i + d).clamp(0, last) as usize] * weight;
                total += weight;
            }
            sum * (1.0 / total)
        })
        .collect()
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The position on one axis that keeps a picture spanning `lo`..`hi` (when placed at 0) over a frame `size` wide, as near
/// to `want` as it can; a picture smaller than the frame is centred.
fn covered(want: f64, lo: f64, hi: f64, size: f64) -> f64 {
    if hi - lo >= size { want.clamp(size - hi, -lo) } else { (size - hi - lo) / 2.0 }
}

/// The poses that stay within [`TOLERANCE`] of all of them when joined straight (Douglas and Peucker). `half` is half the
/// frame's width: what a percent of scale moves the picture's edge by.
fn thinned(poses: &[Pose], half: f64) -> Vec<Pose> {
    fn split(poses: &[Pose], half: f64, from: usize, to: usize, keep: &mut [bool]) {
        let mut open = vec![(from, to)];
        while let Some((a, b)) = open.pop() {
            let (pa, pb) = (poses[a], poses[b]);
            let span = ((pb.time - pa.time).0 as f64).max(1.0);
            let off = |i: usize| {
                let (p, u) = (poses[i], (poses[i].time - pa.time).0 as f64 / span);
                let along = (p.pos - pa.pos.lerp(pb.pos, u)).length();
                along.max((p.scale - (pa.scale + (pb.scale - pa.scale) * u)).abs() / 100.0 * half)
            };
            if let Some((i, d)) = (a + 1..b).map(|i| (i, off(i))).max_by(|x, y| x.1.total_cmp(&y.1))
                && d > TOLERANCE
            {
                keep[i] = true;
                open.extend([(a, i), (i, b)]);
            }
        }
    }
    if poses.len() < 3 {
        return poses.to_vec();
    }
    let mut keep = vec![false; poses.len()];
    (keep[0], keep[poses.len() - 1]) = (true, true);
    split(poses, half, 0, poses.len() - 1, &mut keep);
    poses.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// How the camera follows.
#[derive(Clone, Copy, Debug)]
struct Shot {
    zoom: f64,
    /// Smoothing and the length of the zoom in and out, in frames.
    smooth: f64,
    ease: f64,
    /// Whether the shot ends inside the clip and zooms back out.
    returns: bool,
}

/// The camera over the frames `times` (media times), with the target at `points` (clip pixels) in each.
fn camera(s: &Session, seq: ItemId, clip: ClipId, times: &[Tick], points: &[Option<Vec2>], shot: Shot) -> Result<Vec<Pose>> {
    let q = s.project.sequence(seq).ok_or(EngineError::NoSequence)?;
    let (_, it) = q.find_item(clip).ok_or_else(|| bad(ID, "the clip is gone"))?;
    let size = kinema_film_render::source_size(&s.project, it.item).ok_or_else(|| bad(ID, "the clip has no picture"))?;
    let par = kinema_film_render::source_par(&s.project, it.item);
    let (fw, fh) = (f64::from(q.settings.width), f64::from(q.settings.height));
    let points = bridged(points).ok_or_else(|| bad(ID, "the target was not found"))?;
    let points = smoothed(&points, shot.smooth);
    let motion = it.effect("motion").ok_or_else(|| bad(ID, "the clip has no Motion"))?;
    let mut probe = it.clone();
    let last = times.len().saturating_sub(1) as f64;
    let mut out = Vec::with_capacity(times.len());
    for (i, (&time, &target)) in times.iter().zip(&points).enumerate() {
        let i = i as f64;
        let mut near = smoothstep(i / shot.ease.max(1.0));
        if shot.returns {
            near = near.min(smoothstep((last - i) / shot.ease.max(1.0)));
        }
        let base_pos = Some(motion.vec2_at("position", time)).filter(|p| !p.x.is_nan() && !p.y.is_nan()).unwrap_or(Vec2::new(fw / 2.0, fh / 2.0));
        let scale = motion.f64_at("scale", time) * shot.zoom.powf(near);
        place(&mut probe, Vec2::ZERO, scale);
        let m = kinema_film_render::motion_matrix(q, &probe, size, par, time);
        let at = m.apply(target);
        let b = m.bounds(&Rect { x: 0.0, y: 0.0, w: f64::from(size.0), h: f64::from(size.1) });
        let centred = Vec2::new(covered(fw / 2.0 - at.x, b.x, b.right(), fw), covered(fh / 2.0 - at.y, b.y, b.bottom(), fh));
        out.push(Pose { time, pos: base_pos.lerp(centred, near), scale });
    }
    Ok(out)
}

/// Gives `it` a still Motion Position and Scale.
fn place(it: &mut TrackItem, pos: Vec2, scale: f64) {
    if let Some(m) = it.effect_mut("motion") {
        m.params.insert("position".into(), kinema_film_project::Param::new(ParamValue::Vec2(pos)));
        m.params.insert("scale".into(), kinema_film_project::Param::new(ParamValue::Float(scale)));
    }
}

// ------------------------------------------------------------------ the job

/// A running search; its camera is written once, when it ends ([`poll`]).
pub struct PendingFollow {
    job: u64,
    seq: ItemId,
    clip: ClipId,
    times: Vec<Tick>,
    points: Arc<Mutex<Vec<Option<Vec2>>>>,
    shot: Shot,
    /// `Session::document_epoch` when the job started; a different value means the project was replaced.
    epoch: u64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn follow(s: &mut Session, p: &Value) -> Result<Value> {
    let seq_id = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let is_video = |c: &ClipId| seq.video_tracks.iter().any(|t| t.items.iter().any(|i| i.id == *c));
    let clip = clip_p(p, "clip").or_else(|| s.state.selection.iter().copied().find(is_video)).filter(is_video).ok_or_else(|| bad(ID, "select a video clip"))?;
    let (track, it) = seq.find_item(clip).ok_or_else(|| bad(ID, "no such clip"))?;
    if seq.track(track).is_some_and(|t| t.locked) {
        return Err(bad(ID, "track is locked"));
    }
    let motion = it.effect("motion").filter(|m| m.enabled).ok_or_else(|| bad(ID, "turn the clip's Motion on"))?;
    if !motion.param("uniform_scale").and_then(|p| p.value.as_bool()).unwrap_or(true) {
        return Err(bad(ID, "turn Uniform Scale on"));
    }
    if s.follow_jobs.iter().any(|j| j.clip == clip) {
        return Err(bad(ID, "the camera is already looking for a target in this clip"));
    }
    let size = kinema_film_render::source_size(&s.project, it.item).ok_or_else(|| bad(ID, "the clip has no picture"))?;
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let point = p.get("point").and_then(Value::as_array).and_then(|a| Some(Vec2::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
    let point = point.filter(|q| q.x >= 0.0 && q.y >= 0.0 && q.x < w && q.y < h).ok_or_else(|| bad(ID, "need `point` inside the picture"))?;
    let part = match str_p(p, "target").unwrap_or("object") {
        "object" => 0.045,
        "pointer" => 0.011,
        t => return Err(bad(ID, format!("target `{t}`: object or pointer"))),
    };
    let radius = f64_p(p, "radius").filter(|r| r.is_finite()).unwrap_or(w.max(h) * part).clamp(4.0, w.max(h) / 2.0);
    let number = |key: &str, default: f64, lo: f64, hi: f64| f64_p(p, key).filter(|v| v.is_finite()).unwrap_or(default).clamp(lo, hi);
    let rate = seq.settings.frame_rate;
    let fd = rate.frame_duration();
    let fps = 1.0 / fd.seconds().max(1e-6);
    let last = it.end() - Tick(1);
    let start = time_p(s, p, "").unwrap_or(s.playhead()).clamp(it.start, last);
    let wanted = start + Tick::from_seconds_f64(number("length", 4.0, 0.1, 36_000.0));
    let count = ((wanted.min(last) - start).0 / fd.0.max(1)) as usize + 1;
    if count < 3 {
        return Err(bad(ID, "no room before the clip's end: move the playhead back"));
    }
    let ease = (number("ease", 0.6, 0.0, 10.0) * fps).min(count as f64 / 2.0);
    let shot = Shot { zoom: number("zoom", 200.0, 100.0, 1000.0) / 100.0, smooth: number("smooth", 0.35, 0.0, 5.0) * fps, ease, returns: wanted < last };
    let times: Vec<Tick> = (0..count).map(|i| it.source_time_at(start + Tick(fd.0 * i as i64))).collect();
    let src = s.source(it.item).ok_or_else(|| EngineError::Other("the clip has no media to look at".into()))?;

    let least = (MIN_RADIUS / radius).max(WORK_WIDTH / w);
    let scale = least.min(MAX_RADIUS / radius).min(1.0) as f32;
    let id = s.next_job_id();
    let job = crate::Job::new(id, "Follow with Camera".to_string(), crate::JobKind::Other);
    job.progress.total.store(count as u64, Ordering::Relaxed);
    let points: Arc<Mutex<Vec<Option<Vec2>>>> = Arc::default();
    let (prog, res, out, frames) = (job.progress.clone(), job.result.clone(), points.clone(), times.clone());
    let run = move || {
        let t0 = web_time::Instant::now();
        let gray = |t: Tick| {
            let f = src.video_frame(kinema_film_media::FrameRequest { time: t, scale }).ok()?;
            let g = Gray::from_rgba8(f.width as usize, f.height as usize, &f.to_rgba8());
            let k = f.width as f64 / w;
            Some((g, k))
        };
        let mut err = None;
        let mut finder = None;
        let mut found = 0usize;
        for (i, &t) in frames.iter().enumerate() {
            if prog.cancel.load(Ordering::Relaxed) {
                err = Some("stopped".to_string());
                break;
            }
            // a pixel's centre is a whole number in the searched frame and half past one in the clip
            let at = match (gray(t), &mut finder) {
                (None, None) => {
                    err = Some("can't decode the clip".into());
                    break;
                }
                (None, Some(_)) => None,
                (Some((g, k)), slot @ None) => {
                    let here = Vec2::new(point.x * k - 0.5, point.y * k - 0.5);
                    *slot = Finder::new(&g, here, (radius * k).round().max(3.0) as i32);
                    if slot.is_none() {
                        err = Some("nothing to recognise there: click on something with more detail".into());
                        break;
                    }
                    Some(point)
                }
                (Some((g, k)), Some(f)) => f.next(&g).map(|q| Vec2::new((q.x + 0.5) / k, (q.y + 0.5) / k)),
            };
            found += usize::from(at.is_some());
            lock(&out).push(at);
            prog.done.store(i as u64 + 1, Ordering::Relaxed);
            *lock(&prog.status) = format!("Frame {} of {}", i + 1, frames.len());
        }
        if err.is_none() && found * 4 < frames.len() {
            err = Some("lost the target almost at once: click nearer its middle".into());
        }
        let secs = t0.elapsed().as_secs_f64();
        *lock(&prog.status) = match &err {
            Some(e) => e.clone(),
            None => format!("Seen in {found} of {} frames, {secs:.1}s", frames.len()),
        };
        let report = kinema_film_export::Report {
            path: String::new(),
            frames: found as u64,
            seconds: secs,
            bytes: 0,
            render_fps: frames.len() as f64 / secs.max(1e-6),
            ..Default::default()
        };
        *lock(&res) = Some(err.map_or(Ok(report), Err));
        prog.finished.store(true, Ordering::Relaxed);
    };
    let run = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), run);
    s.jobs.push(job);
    s.follow_jobs.push(PendingFollow { job: id, seq: seq_id, clip, times, points, shot, epoch: s.document_epoch });
    if bool_p(p, "wait").unwrap_or(false) || cfg!(target_arch = "wasm32") {
        run();
        poll(s);
    } else {
        crate::export_tools::spawn_job(s, id, "kinema-follow", run)?;
    }
    let st = s.jobs.iter().find(|j| j.id == id).map(crate::Job::to_json).unwrap_or(Value::Null);
    Ok(json!({"job": id, "frames": count, "status": st}))
}

/// Cancel and drop every search: the project was replaced.
pub fn discard_jobs(s: &mut Session) {
    for pj in std::mem::take(&mut s.follow_jobs) {
        if let Some(j) = s.jobs.iter().find(|j| j.id == pj.job) {
            j.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Write the camera of every search that ended. Called where the mask tracking is.
pub fn poll(s: &mut Session) {
    let over = |s: &Session, pj: &PendingFollow| s.jobs.iter().find(|j| j.id == pj.job).is_none_or(|j| j.progress.finished.load(Ordering::Relaxed));
    while let Some(i) = s.follow_jobs.iter().position(|pj| over(s, pj)) {
        let pj = s.follow_jobs.remove(i);
        if pj.epoch != s.document_epoch {
            continue;
        }
        let result = s.jobs.iter().find(|j| j.id == pj.job).and_then(|j| lock(&j.result).as_ref().map(|r| r.as_ref().map(|_| ()).map_err(Clone::clone)));
        let written = match result {
            Some(Ok(())) => write(s, &pj),
            // stopping leaves the clip as it was
            Some(Err(e)) if e == "stopped" => continue,
            Some(Err(e)) => Err(EngineError::Other(e)),
            None => Err(EngineError::Other("the search ended without a result".into())),
        };
        match written {
            Ok(()) => s.toast("Follow with Camera: done"),
            Err(e) => s.error_toast(ID, format!("Follow with Camera: {e}")),
        }
    }
}

/// Replace the Position and Scale keyframes inside the shot with the camera's.
fn write(s: &mut Session, pj: &PendingFollow) -> Result<()> {
    let points = lock(&pj.points).clone();
    let mut poses = camera(s, pj.seq, pj.clip, &pj.times, &points, pj.shot)?;
    // a reversed clip runs backwards through its media, and a slow or held one shows a media time more than once
    poses.sort_by_key(|p| p.time);
    poses.dedup_by_key(|p| p.time);
    let half = s.project.sequence(pj.seq).map_or(960.0, |q| f64::from(q.settings.width) / 2.0);
    let poses = thinned(&poses, half);
    let (Some(first), Some(last)) = (poses.first().map(|p| p.time), poses.last().map(|p| p.time)) else { return Ok(()) };
    let clip = pj.clip;
    let seq = pj.seq;
    s.edit_merged("Follow with Camera", &format!("follow-{}", pj.job), move |pr, _| {
        let q = pr.sequence_mut(seq).ok_or(EngineError::NoSequence)?;
        let (_, it) = q.find_item_mut(clip).ok_or(kinema_film_edit::EditError::NoItem(clip))?;
        let m = it.effect_mut("motion").ok_or_else(|| bad(ID, "the clip has no Motion"))?;
        let lanes: [(&str, fn(&Pose) -> ParamValue); 2] = [("position", |p| ParamValue::Vec2(p.pos)), ("scale", |p| ParamValue::Float(p.scale))];
        for (id, value) in lanes {
            let param = m.params.entry(id.to_string()).or_insert_with(|| kinema_film_project::Param::new(value(&poses[0])));
            param.keyframes.retain(|k| k.time < first || k.time > last);
            param.keyframes.extend(poses.iter().map(|p| {
                let mut k = Keyframe::new(p.time, value(p));
                k.interp = Interpolation::Linear;
                k
            }));
            param.keyframes.sort_by_key(|k| k.time);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinema_film_frame::VideoFrame;
    use kinema_film_media::{FrameRequest, MediaSource};
    use kinema_film_time::FrameRate;

    const W: usize = 640;
    const H: usize = 360;

    /// Where the pointer's tip is at `f` frames: a wander, a stop, and a flick across the screen at frame 40.
    fn tip(f: f64) -> Vec2 {
        if f < 40.0 { Vec2::new(150.0 + f * 3.0, 120.0 + (f / 6.0).sin() * 30.0) } else { Vec2::new(500.0 - (f - 40.0), 260.0) }
    }

    /// A still, busy screen with a small arrow over it.
    fn screen(f: f64) -> Vec<u8> {
        let mut px = vec![255u8; W * H * 4];
        let at = tip(f);
        for y in 0..H {
            for x in 0..W {
                let cell = ((x / 23) * 7 + (y / 17) * 13) % 11;
                let mut v = 40.0 + cell as f64 * 12.0;
                let (dx, dy) = (x as f64 - at.x, y as f64 - at.y);
                if (0.0..16.0).contains(&dy) && dx >= 0.0 && dx < dy * 0.7 {
                    v = if dx < 1.5 || dx > dy * 0.7 - 1.5 || dy > 14.0 { 0.0 } else { 255.0 };
                }
                px[(y * W + x) * 4..][..3].fill(v as u8);
            }
        }
        px
    }

    struct Screen {
        info: kinema_film_media::MediaInfo,
        hidden: std::ops::Range<i64>,
    }

    impl MediaSource for Screen {
        fn info(&self) -> &kinema_film_media::MediaInfo {
            &self.info
        }
        fn video_frame(&self, req: FrameRequest) -> kinema_film_media::Result<Arc<VideoFrame>> {
            let f = FrameRate::FPS_24.frame_at(req.time);
            let f = if self.hidden.contains(&f) { -1000.0 } else { f as f64 };
            Ok(Arc::new(VideoFrame::rgba8(W as u32, H as u32, screen(f))))
        }
        fn audio(&self, _start: i64, frames: usize, sample_rate: u32) -> kinema_film_media::Result<kinema_film_frame::AudioBuffer> {
            Ok(kinema_film_frame::AudioBuffer::silence(sample_rate, 2, frames))
        }
    }

    fn gray(f: f64) -> Gray {
        Gray::from_rgba8(W, H, &screen(f))
    }

    #[test]
    fn the_finder_follows_a_small_pointer_over_a_still_screen_and_through_a_flick() {
        // the middle of the arrow, not its tip
        let body = |f: f64| tip(f) + Vec2::new(4.0, 9.0);
        let mut finder = Finder::new(&gray(0.0), body(0.0), 9).unwrap();
        for f in 1..60 {
            let at = finder.next(&gray(f as f64)).unwrap_or_else(|| panic!("lost at frame {f}"));
            let off = (at - body(f as f64)).length();
            assert!(off < 2.0, "frame {f}: {off:.2} px off");
        }
        // gone from the picture: not seen, rather than seen elsewhere
        assert!(finder.next(&gray(-1000.0)).is_none());
        // and nothing to follow on a flat picture
        assert!(Finder::new(&Gray::new(64, 64, vec![0.5; 64 * 64]), Vec2::new(32.0, 32.0), 9).is_none());
    }

    #[test]
    fn gaps_are_bridged_and_the_path_is_smoothed() {
        let v = |x: f64| Vec2::new(x, 0.0);
        assert_eq!(bridged(&[None, Some(v(1.0)), None, Some(v(3.0)), None]).unwrap(), [v(1.0), v(1.0), v(2.0), v(3.0), v(3.0)]);
        assert!(bridged(&[None, None]).is_none());
        let step: Vec<Vec2> = (0..40).map(|i| v(if i < 20 { 0.0 } else { 100.0 })).collect();
        let soft = smoothed(&step, 4.0);
        assert!(soft.windows(2).all(|w| w[1].x >= w[0].x && w[1].x - w[0].x < 12.0));
        assert_eq!(smoothed(&step, 0.0), step);
    }

    #[test]
    fn straight_camera_moves_need_two_keyframes() {
        let pose = |i: i64, y: f64| Pose { time: Tick(i * 1000), pos: Vec2::new(i as f64 * 5.0, y), scale: 100.0 + i as f64 };
        let line: Vec<Pose> = (0..50).map(|i| pose(i, 0.0)).collect();
        assert_eq!(thinned(&line, 960.0).len(), 2);
        let bump: Vec<Pose> = (0..50).map(|i| pose(i, if i == 20 { 30.0 } else { 0.0 })).collect();
        assert!(thinned(&bump, 960.0).contains(&bump[20]));
    }

    fn session(hidden: std::ops::Range<i64>) -> (Session, ClipId) {
        crate::masks_tests::session_with(W as u32, H as u32, 72, move |info| Arc::new(Screen { info, hidden }))
    }

    #[test]
    fn follow_zooms_in_keeps_the_target_centred_and_comes_back() {
        let (mut s, clip) = session(30..34);
        let undo = s.history.undo.len();
        let rate = FrameRate::FPS_24;
        let at = tip(0.0) + Vec2::new(4.5, 9.5);
        s.set_playhead(Tick::ZERO);
        let r = s
            .execute(ID, json!({"clip": clip.0, "point": [at.x, at.y], "radius": 9, "length": 2.5, "zoom": 250, "smooth": 0.0, "ease": 0.25, "wait": true}))
            .unwrap();
        assert!(s.follow_jobs.is_empty(), "{r}");
        assert_eq!(s.history.undo.len(), undo + 1, "one undo step: {r}");
        let q = s.active_sequence().unwrap();
        let it = q.find_item(clip).unwrap().1;
        let motion = it.effect("motion").unwrap();
        let (fw, fh) = (f64::from(q.settings.width), f64::from(q.settings.height));
        let base = motion.f64_at("scale", Tick::ZERO);
        for f in [10, 20, 36, 45, 50] {
            let t = rate.tick_of(f);
            assert!((motion.f64_at("scale", t) - base * 2.5).abs() < 1.0, "zoomed in at {f}");
            let m = kinema_film_render::motion_matrix(q, it, (W as u32, H as u32), None, t);
            let seen = m.apply(tip(f as f64) + Vec2::new(4.5, 9.5));
            // in the frame always, and in its middle unless the picture's edge stops the camera
            let b = m.bounds(&Rect { x: 0.0, y: 0.0, w: W as f64, h: H as f64 });
            assert!(b.x < 0.6 && b.y < 0.6 && b.right() > fw - 0.6 && b.bottom() > fh - 0.6, "no empty edge at {f}: {b:?}");
            let edge = |lo: f64, hi: f64, size: f64| lo > -1.0 || hi < size + 1.0;
            assert!((seen.x - fw / 2.0).abs() < 8.0 || edge(b.x, b.right(), fw), "frame {f}: {seen:?}");
            assert!((seen.y - fh / 2.0).abs() < 8.0 || edge(b.y, b.bottom(), fh), "frame {f}: {seen:?}");
        }
        // back where it was at the end, and after it
        for f in [60, 70] {
            assert!((motion.f64_at("scale", rate.tick_of(f)) - base).abs() < 0.5, "back out at {f}");
        }
        let n = motion.param("position").unwrap().keyframes.len();
        assert!(n < 61, "{n} keyframes");
    }

    #[test]
    fn follow_refuses_what_it_cannot_follow() {
        let (mut s, clip) = session(0..0);
        assert!(s.execute(ID, json!({"clip": clip.0})).is_err(), "no point");
        assert!(s.execute(ID, json!({"clip": clip.0, "point": [9999, 5]})).is_err(), "off the picture");
        assert!(s.execute(ID, json!({"clip": clip.0, "point": [50, 50], "target": "dog"})).is_err());
        let before = s.history.undo.len();
        // the middle of a flat cell
        s.execute(ID, json!({"clip": clip.0, "point": [34, 25], "radius": 4, "wait": true})).unwrap();
        assert_eq!(s.history.undo.len(), before, "nothing written");
    }

    #[test]
    fn a_reversed_clip_is_followed_too() {
        let (mut s, clip) = session(0..0);
        s.execute("clip.speedDuration", json!({"clips": [clip.0], "speed": 100.0, "reverse": true})).unwrap();
        let it = s.active_sequence().unwrap().find_item(clip).unwrap().1.clone();
        assert!(it.reverse);
        let f = FrameRate::FPS_24.frame_at(it.source_time_at(it.start)) as f64;
        let at = tip(f) + Vec2::new(4.5, 9.5);
        s.set_playhead(it.start);
        s.execute(ID, json!({"clip": clip.0, "point": [at.x, at.y], "radius": 9, "length": 1.0, "wait": true})).unwrap();
        let keys = &s.active_sequence().unwrap().find_item(clip).unwrap().1.effect("motion").unwrap().param("position").unwrap().keyframes;
        assert!(keys.len() > 2 && keys.windows(2).all(|w| w[0].time < w[1].time));
    }
}
