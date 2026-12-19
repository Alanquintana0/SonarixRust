// Cairo renderers for the seventeen classic spectrum and waveform effects.
use super::*;
use gtk::cairo::{Context, Format, ImageSurface, LinearGradient};
use std::f64::consts::{PI, TAU};
pub const NAMES: [&str; 17] = [
    "Fire bars",
    "Silver bars",
    "Mirror glow",
    "Scope",
    "Waterfall",
    "Circle",
    "Classic bars",
    "Rainbow bars",
    "Neon mirror",
    "LED dots",
    "Spectrum line",
    "Starfield",
    "Tunnel",
    "Ring wave",
    "Phase scope",
    "Fountain",
    "Plasma",
];
const W: f64 = 526.;
const H: f64 = 232.;
fn rnd() -> f64 {
    rand::random()
}
fn color(c: &Context, n: u32) {
    c.set_source_rgb(
        (n >> 16) as f64 / 255.,
        (n >> 8 & 255) as f64 / 255.,
        (n & 255) as f64 / 255.,
    )
}
fn gradient(c: &Context, colors: &[(f64, u32)]) {
    let g = LinearGradient::new(0., H, 0., 0.);
    for &(f, n) in colors {
        g.add_color_stop_rgb(
            f,
            (n >> 16) as f64 / 255.,
            (n >> 8 & 255) as f64 / 255.,
            (n & 255) as f64 / 255.,
        )
    }
    let _ = c.set_source(g);
}
fn hue(c: &Context, h: f64, a: f64) {
    let ch = |n: f64| (((h / 60. + n).rem_euclid(6.) - 3.).abs() - 1.).clamp(0., 1.) * 0.88 + 0.1;
    c.set_source_rgba(ch(0.), ch(4.), ch(2.), a);
}
fn rect(c: &Context, x: f64, y: f64, w: f64, h: f64) {
    c.rectangle(x, y, w, h);
    let _ = c.fill();
}
#[derive(Default)]
pub struct Visual {
    frame: Option<ImageSurface>,
    bars: Vec<f64>,
    peaks: Vec<f64>,
    velocity: Vec<f64>,
    phase: f64,
    stars: Vec<[f64; 3]>,
    particles: Vec<[f64; 6]>,
}
impl Visual {
    fn step(&mut self, bins: &[f32; 36], n: usize, fall: f64) {
        if self.bars.len() != n {
            self.bars = vec![0.; n];
            self.peaks = vec![0.; n];
            self.velocity = vec![0.; n];
        }
        for i in 0..n {
            let pos = i as f64 * 35. / (n - 1) as f64;
            let k = pos as usize;
            let v = bins[k] as f64 + (bins[(k + 1).min(35)] - bins[k]) as f64 * pos.fract();
            self.bars[i] = v.max(self.bars[i] - fall);
            if self.bars[i] >= self.peaks[i] {
                self.peaks[i] = self.bars[i];
                self.velocity[i] = -0.012;
            } else {
                self.velocity[i] += 0.0016;
                self.peaks[i] = (self.peaks[i] - self.velocity[i].max(0.)).max(0.);
            }
        }
    }
    fn render(
        &mut self,
        style: usize,
        bins: &[f32; 36],
        wave: &[f32],
        playing: bool,
    ) -> Result<(), gtk::cairo::Error> {
        let n = [
            52, 87, 87, 32, 58, 64, 32, 65, 65, 43, 43, 32, 32, 32, 32, 32, 32,
        ][style];
        self.step(
            bins,
            n,
            match style {
                1 | 2 | 5 | 8 => 0.03,
                10 => 0.025,
                11.. => 0.04,
                _ => 0.035,
            },
        );
        let b = &self.bars;
        let level = b.iter().sum::<f64>() / n as f64;
        let bass = b[..4].iter().sum::<f64>() / 4.;
        if playing {
            self.phase += match style {
                11 => 0.006 + bass * 0.045 + level * 0.01,
                12 => 0.012 + level * 0.05,
                16 => 0.02 + level * 0.09,
                _ => 0.08,
            };
        }
        let t = self.phase;
        let sample = |i: usize, n: usize| {
            if !playing {
                0.
            } else if !wave.is_empty() {
                wave[(i % n) * wave.len() / n] as f64
            } else {
                let x = i as f64;
                (x * 0.09 + t * 9.).sin() * 0.4 + (x * 0.023 - t * 4.).sin() * 0.3
            }
        };
        let old = self.frame.take();
        let frame = if style == 4 || old.is_none() {
            ImageSurface::create(Format::Rgb24, W as i32, H as i32)?
        } else {
            old.as_ref().unwrap().clone()
        };
        let c = &Context::new(&frame)?;
        if style == 4 {
            if let Some(prev) = old {
                c.set_source_surface(prev, -4., 0.)?;
                c.paint()?;
            }
        } else if (11..=15).contains(&style) {
            c.set_source_rgba(0., 0., 0., [0.35, 0.3, 0.28, 0.25, 0.22][style - 11]);
            c.paint()?;
        } else {
            color(
                c,
                match style {
                    0 => 0x050302,
                    1 => 0x121212,
                    3 => 0x020a04,
                    _ => 0x04040a,
                },
            );
            c.paint()?;
        }
        match style {
            0 | 1 | 7 | 8 => {
                let bw = [10., 6., 8., 8.][match style {
                    0 => 0,
                    1 => 1,
                    7 => 2,
                    _ => 3,
                }];
                if style == 0 {
                    gradient(
                        c,
                        &[
                            (0., 0x7a0000),
                            (0.35, 0xe03000),
                            (0.7, 0xff9a00),
                            (1., 0xffe85a),
                        ],
                    )
                }
                if style == 1 {
                    gradient(c, &[(0., 0x3a3a3a), (0.6, 0xb8b8b8), (1., 0xffffff)])
                }
                if style == 8 {
                    gradient(c, &[(0., 0x9024ff), (0.5, 0x21fbff), (1., 0xff169a)])
                }
                for (i, v) in b.iter().enumerate() {
                    let x = i as f64 * bw;
                    if style == 7 {
                        hue(c, i as f64 * 300. / n as f64 + t * 25., 1.);
                    }
                    if style == 8 {
                        let h = (v * 112.).max(2.);
                        rect(c, x, 116. - h, bw - 2., 2. * h)
                    } else {
                        let h = v * 230.;
                        rect(c, x, H - h, bw - if style == 1 { 1. } else { 2. }, h)
                    }
                }
                if style != 8 {
                    color(c, if style == 0 { 0xfff6c8 } else { 0xffffff });
                    for (i, v) in self.peaks.iter().enumerate() {
                        if *v > 0.02 {
                            rect(c, i as f64 * bw, 230. - v * 228., bw - 2., 2.)
                        }
                    }
                }
            }
            2 => {
                for factor in [1., -0.5] {
                    let base = H * 0.66;
                    c.move_to(0., base);
                    for (i, v) in b.iter().enumerate() {
                        c.line_to(i as f64 * W / (n - 1) as f64, base - factor * v * base);
                    }
                    c.line_to(W, base);
                    gradient(
                        c,
                        &[
                            (0., 0x021b23),
                            (0.34, 0x20c0a0),
                            (0.66, 0x60ffe0),
                            (1., 0xffffff),
                        ],
                    );
                    c.fill()?;
                }
                color(c, 0xc8fff0);
                rect(c, 0., H * 0.66, W, 2.);
            }
            3 => {
                color(c, 0x0a2a12);
                for x in (0..526).step_by(32) {
                    rect(c, x as f64, 0., 1., H)
                }
                for y in (20..232).step_by(32) {
                    rect(c, 0., y as f64, W, 1.)
                }
                color(c, 0x63ff91);
                for i in 0..263 {
                    c.line_to(i as f64 * 2., 116. + sample(i, 263) * 110.)
                }
                c.stroke()?;
            }
            4 => {
                for (i, v) in b.iter().enumerate() {
                    color(c, 0);
                    rect(c, W - 4., H - (i + 1) as f64 * 4., 4., 4.);
                    hue(c, 255. - v * 255., *v);
                    rect(c, W - 4., H - (i + 1) as f64 * 4., 4., 4.);
                }
            }
            5 => {
                c.set_line_width(4.);
                for i in 0..64 {
                    let a = t / 9. + i as f64 * TAU / 64.;
                    let v = b[i.min(63 - i) * 2];
                    hue(c, i as f64 * 360. / 64., 1.);
                    for r in [H * 0.2, H * (0.2 + 0.28 * v)] {
                        c.line_to(W / 2. + r * a.cos(), H / 2. + r * a.sin())
                    }
                    c.stroke()?;
                }
            }
            6 | 9 => {
                let led = style == 9;
                let rows = if led { 19 } else { 58 };
                for (i, v) in b.iter().enumerate() {
                    for j in 0..rows {
                        let f = j as f64 / rows as f64;
                        let lit = f < *v;
                        let peak = j + 1 == (self.peaks[i] * rows as f64).round() as usize;
                        if led {
                            color(
                                c,
                                if !lit && !peak {
                                    0x18201a
                                } else if f > 0.78 {
                                    0xff3a2a
                                } else if f > 0.5 {
                                    0xffd02a
                                } else {
                                    0x3aff5a
                                },
                            );
                            c.arc(11. + 12. * i as f64, 224. - 12. * j as f64, 4.32, 0., TAU);
                            c.fill()?;
                        } else if lit || peak {
                            color(
                                c,
                                if peak {
                                    0xffffff
                                } else if f > 0.8 {
                                    0xe02000
                                } else if f > 0.55 {
                                    0xe0c000
                                } else {
                                    0x00c000
                                },
                            );
                            rect(c, i as f64 * 16., 228. - 4. * j as f64, 12., 3.)
                        }
                    }
                }
            }
            10 => {
                gradient(
                    c,
                    &[
                        (0., 0xff3a2a),
                        (0.25, 0xffd23a),
                        (0.5, 0x3aff8a),
                        (0.75, 0x20a4ff),
                        (1., 0xc43aff),
                    ],
                );
                c.set_line_width(4.);
                let step = W / (n - 1) as f64;
                c.move_to(0., 228. - b[0] * 220.);
                for i in 1..n {
                    let x = (i as f64 - 0.5) * step;
                    let y = 228. - b[i] * 220.;
                    c.curve_to(x, 228. - b[i - 1] * 220., x, y, x + step / 2., y);
                }
                c.stroke()?;
            }
            11 => {
                if self.stars.is_empty() {
                    self.stars = (0..260)
                        .map(|_| [rnd() * 2. - 1., rnd() * 2. - 1., rnd()])
                        .collect();
                }
                for [x, y, z] in &mut self.stars {
                    if playing {
                        *z -= 0.006 + bass * 0.045 + level * 0.01;
                    }
                    if *z <= 0.02 || x.abs() > *z || y.abs() > *z {
                        *x = rnd() * 2. - 1.;
                        *y = rnd() * 2. - 1.;
                        *z = 1.;
                    }
                    let k = 1. - *z;
                    c.set_source_rgba(0.78 + 0.22 * k, 0.82 + 0.18 * k, 1., 0.5 + k * 0.5);
                    let sz = (k * 6.8).max(1.);
                    rect(c, W / 2. * (1. + *x / *z), H / 2. * (1. + *y / *z), sz, sz);
                }
            }
            12 => {
                c.set_line_width(2. + 6. * bass);
                for k in 0..14 {
                    let f = ((k as f64 + t * 4.) % 14.) / 14.;
                    let r = f * f * W.hypot(H) / 2.;
                    hue(c, k as f64 * 26. + t * 90., (f * 3.).min(1.));
                    for a in 0..=48 {
                        let angle = a as f64 / 48. * TAU;
                        let radius = r * (1. + b[(a % 48) * n / 48] * 0.18 * f);
                        c.line_to(
                            W / 2. + radius * angle.cos() * 1.25,
                            H / 2. + radius * angle.sin(),
                        );
                    }
                    c.stroke()?;
                }
            }
            13 | 14 => {
                hue(c, t * 33., 1.);
                c.set_line_width(2.5);
                if style == 13 {
                    for i in 0..=200 {
                        let a = i as f64 / 200. * TAU;
                        let r = H * 0.3 * (1. + sample(i, 200) * 0.55);
                        c.line_to(W / 2. + r * a.cos(), H / 2. + r * a.sin());
                    }
                } else {
                    for i in 0..512 {
                        let x = sample(i, 512);
                        let y = sample((i + 37) % 512, 512);
                        c.line_to(
                            W / 2. + H * 0.46 * (x * t.cos() - y * t.sin()),
                            H / 2. + H * 0.46 * (x * t.sin() + y * t.cos()),
                        );
                    }
                }
                c.stroke()?;
            }
            15 => {
                for (i, v) in b.iter().enumerate() {
                    if playing && *v >= 0.15 && rnd() < *v && self.particles.len() < 900 {
                        self.particles.push([
                            (i as f64 + rnd()) / 32. * W,
                            H,
                            (rnd() - 0.5) * 2.4,
                            -(2. + v * v * 9.) * 2.,
                            i as f64 / 32. * 280.,
                            1.,
                        ]);
                    }
                }
                self.particles.retain_mut(|[x, y, vx, vy, col, life]| {
                    *x += *vx;
                    *y += *vy;
                    *vy += 0.24;
                    *life -= 0.008;
                    if *y > H + 2. || *life <= 0. {
                        return false;
                    }
                    hue(c, *col, *life);
                    rect(c, *x, *y, 3.2, 3.2);
                    true
                });
            }
            _ => {
                let mut data = Vec::with_capacity(96 * 42 * 4);
                for y in 0..42 {
                    for x in 0..96 {
                        let (x, y) = (x as f64, y as f64);
                        let v = (x * 0.11 * (1. + bass * 1.5) + t).sin()
                            + (y * 0.15 - t * 1.3).sin()
                            + ((x + y) * 0.07 + t * 0.7).sin()
                            + ((x - 48.).hypot(y - 21.) * 0.16 - t * 1.7).sin();
                        let ch = |a: f64| {
                            ((128. + 127. * (v * PI + t + a).sin()) * (0.3 + level * 0.7)) as u32
                        };
                        data.extend_from_slice(
                            &(ch(0.) << 16 | ch(2.1) << 8 | ch(4.2)).to_ne_bytes(),
                        );
                    }
                }
                let img = ImageSurface::create_for_data(data, Format::Rgb24, 96, 42, 384)?;
                c.scale(W / 96., H / 42.);
                c.set_source_surface(img, 0., 0.)?;
                c.paint()?;
            }
        }
        self.frame = Some(frame);
        Ok(())
    }
}
impl App {
    pub fn set_visual(&self, k: usize) {
        self.visual.set(k % NAMES.len());
        self.fx.replace(Default::default());
        self.views[5].queue_draw();
    }
    pub fn cycle_visual(&self, op: usize) {
        let n = NAMES.len();
        let step = match op {
            0 => n - 1,
            1 => 1,
            _ => 1 + rand::random::<usize>() % (n - 1),
        };
        self.set_visual(self.visual.get() + step);
    }
    pub fn draw_visual(&self, p: &Player, c: &Context, w: i32, h: i32) {
        if h < 50 {
            return;
        }
        let k = self.visual.get();
        let mut fx = self.fx.borrow_mut();
        let wave = p.a.wave.lock().unwrap().clone();
        if fx
            .render(k, &p.spectrum, &wave, p.state() == State::Playing)
            .is_err()
        {
            return;
        }
        let _ = c.save();
        c.translate(12., 36.);
        c.scale((w - 24) as f64 / W, (h - 76) as f64 / H);
        let _ = c.set_source_surface(fx.frame.as_ref().unwrap(), 0., 0.);
        let _ = c.paint();
        let _ = c.restore();
        let cfg = self.cfg.borrow();
        let overlay = |line: &str, y: f64| {
            let _ = c.save();
            c.rectangle(12., y - 17., (w - 24) as f64, 23.);
            c.clip();
            c.set_source_rgba(0., 0., 0., 0.75);
            let _ = c.paint();
            c.set_font_size(15.);
            let line = line.replace(['\n', '\r', '\0'], " ");
            let width = c.text_extents(&line).map_or(0., |e| e.width());
            c.move_to(((w as f64 - width) / 2.).max(16.), y);
            color(c, 0xffffff);
            let _ = c.show_text(&line);
            let _ = c.restore();
        };
        if cfg.overlay_lyrics {
            if let Some(line) = self
                .lyrics_text
                .text()
                .lines()
                .nth(1)
                .filter(|s| !s.is_empty())
            {
                overlay(line, h as f64 - 48.)
            }
        }
        if cfg.overlay_comments {
            let feed = self.comments_feed.borrow();
            if !feed.is_empty() {
                overlay(&feed[(p.time().0 / 8000000000) as usize % feed.len()], 55.)
            }
        }
        color(c, 0xababc9);
        c.set_font_size(13.);
        let label = NAMES[k].to_uppercase();
        let width = c.text_extents(&label).map(|e| e.width()).unwrap_or(102.);
        c.move_to((w as f64 - width - 16.).max(215.), h as f64 - 16.);
        let _ = c.show_text(&label);
    }
}
#[test]
fn distinct_styles() {
    let mut images = std::collections::HashSet::new();
    for k in 0..NAMES.len() {
        let mut fx = Visual::default();
        let mut bins = [0.6; 36];
        bins[0] = 1.;
        for _ in 0..3 {
            fx.render(k, &bins, &[], true).unwrap();
        }
        let mut img = fx.frame.take().unwrap();
        assert!(images.insert(img.data().unwrap().to_vec()), "{}", NAMES[k]);
    }
}
impl App {
    pub fn visual_menu(self: &Rc<Self>) {
        let mut actions: Actions = vec![];
        for (i, name) in NAMES.iter().enumerate() {
            let a = self.clone();
            actions.push((
                format!(
                    "{}{}",
                    if i == self.visual.get() {
                        "✓ "
                    } else {
                        "    "
                    },
                    name
                ),
                Box::new(move || a.set_visual(i)),
            ));
        }
        let a = self.clone();
        actions.push((
            format!(
                "{}New look with every song",
                if self.cfg.borrow().visual_auto {
                    "✓ "
                } else {
                    "    "
                }
            ),
            Box::new(move || {
                let mut cfg = a.cfg.borrow_mut();
                cfg.visual_auto = !cfg.visual_auto;
            }),
        ));
        let a = self.clone();
        actions.push(("Close".into(), Box::new(move || a.toggle(5))));
        menu(actions);
    }
}
