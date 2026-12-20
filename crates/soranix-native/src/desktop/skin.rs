use super::{font, services, Player};
use gstreamer::State;
use gtk::{cairo, gdk::prelude::GdkContextExt, gdk_pixbuf::Pixbuf};
use std::{collections::HashMap, io::Read, sync::OnceLock};
pub const SKINS: &[(&str, &[u8])] = &[
    ("Classic", include_bytes!("../../assets/skins/Classic.wsz")),
    (
        "Classic Amber",
        include_bytes!("../../assets/skins/Classic Amber.wsz"),
    ),
    (
        "Classic Cherry",
        include_bytes!("../../assets/skins/Classic Cherry.wsz"),
    ),
    (
        "Classic Emerald",
        include_bytes!("../../assets/skins/Classic Emerald.wsz"),
    ),
    (
        "Bento Classified",
        include_bytes!("../../assets/skins/Bento Classified.wsz"),
    ),
    (
        "Nucleo NLog",
        include_bytes!("../../assets/skins/Nucleo NLog.wsz"),
    ),
];
pub type Sheets = HashMap<String, Pixbuf>;

#[derive(Clone, Debug, Default)]
pub struct SkinRegion {
    pub normal: Vec<Vec<(i32, i32)>>,
    pub windowshade: Vec<Vec<(i32, i32)>>,
    pub equalizer: Vec<Vec<(i32, i32)>>,
    pub equalizer_ws: Vec<Vec<(i32, i32)>>,
}

#[derive(Clone, Copy, Debug)]
pub struct SkinPalette {
    pub panel: [u8; 3],
    pub head: [u8; 3],
    pub field: [u8; 3],
    pub label: [u8; 3],
    pub selected: [u8; 3],
    pub border_hi: [u8; 3],
    pub border_lo: [u8; 3],
}

fn shift_rgb([r, g, b]: [u8; 3], delta: i16) -> [u8; 3] {
    [
        (r as i16 + delta).clamp(0, 255) as u8,
        (g as i16 + delta).clamp(0, 255) as u8,
        (b as i16 + delta).clamp(0, 255) as u8,
    ]
}

fn blend_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let mix = |x: u8, y: u8| ((x as f32 * (1. - t) + y as f32 * t).round().clamp(0., 255.)) as u8;
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

fn rgb_to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255., g as f32 / 255., b as f32 / 255.);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let l = (mx + mn) * 0.5;
    let s = if d == 0. {
        0.
    } else {
        d / (1. - (2. * l - 1.).abs())
    };
    let mut h = if d == 0. {
        0.
    } else if (mx - r).abs() < f32::EPSILON {
        ((g - b) / d) % 6.
    } else if (mx - g).abs() < f32::EPSILON {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    h *= 60.;
    if h < 0. {
        h += 360.;
    }
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let a = s * l.min(1. - l);
    let f = |n: f32| {
        let k = (n + h / 30.) % 12.;
        let v = l - a * (k - 3.).min(9. - k).clamp(-1., 1.);
        (v * 255.).round().clamp(0., 255.) as u8
    };
    [f(0.), f(8.), f(4.)]
}

fn service_rgb(service: usize) -> [u8; 3] {
    let v = u32::from_str_radix(&services::COLORS[service][1..], 16).unwrap_or(0x33ff33);
    [((v >> 16) & 255) as u8, ((v >> 8) & 255) as u8, (v & 255) as u8]
}

fn badge_rgba() -> Option<&'static (u32, u32, Vec<u8>)> {
    static BADGE: OnceLock<Option<(u32, u32, Vec<u8>)>> = OnceLock::new();
    BADGE
        .get_or_init(|| {
            let img = image::load_from_memory(include_bytes!("../../assets/icons/badge.png"))
                .ok()?
                .into_rgba8();
            let (w, h) = img.dimensions();
            Some((w, h, img.into_raw()))
        })
        .as_ref()
}

fn sample_bolt_rgb(art: Option<&Sheets>, pal: SkinPalette) -> [u8; 3] {
    if let Some(sheets) = art {
        let mut best = (0u16, pal.selected);
        for y in 89..=107 {
            for x in 249..=267 {
                if let Some(rgb) = pixel(sheets, "main", x, y) {
                    let maxc = rgb[0].max(rgb[1]).max(rgb[2]) as u16;
                    let minc = rgb[0].min(rgb[1]).min(rgb[2]) as u16;
                    let sat = maxc - minc;
                    if sat > best.0 && maxc >= 90 {
                        best = (sat, rgb);
                    }
                }
            }
        }
        if best.0 >= 45 {
            return best.1;
        }
    }
    if pal.selected == [0x00, 0x00, 0xc6] {
        return [0xf0, 0xb8, 0x20];
    }
    pal.selected
}

pub fn draw_pixel_logo(
    c: &cairo::Context,
    service: usize,
    art: Option<&Sheets>,
    pal: Option<SkinPalette>,
) {
    let Some((w, h, base)) = badge_rgba() else {
        return;
    };
    let (bx, by) = if pal.is_some() { (247., 87.) } else { (248., 86.) };
    let (one, two) = if let Some(p) = pal {
        let bolt_rgb = sample_bolt_rgb(art, p);
        let (h, s, mut l) = rgb_to_hsl(bolt_rgb);
        if l < 0.42 {
            l = 0.52;
        } else if l > 0.78 {
            l = 0.65;
        }
        let accent = (h, s.max(0.45), l);
        (accent, accent)
    } else {
        let one = rgb_to_hsl(service_rgb(service));
        let two = if service == 2 {
            rgb_to_hsl([0x1a, 0x1a, 0x1a])
        } else {
            one
        };
        (one, two)
    };
    let mut pixels = base.clone();
    let half = *w as usize / 2;
    for (idx, px) in pixels.chunks_exact_mut(4).enumerate() {
        if px[3] < 8 {
            continue;
        }
        let (hue, sat, l) = rgb_to_hsl([px[0], px[1], px[2]]);
        if sat > 0.08 && (70.0..=170.0).contains(&hue) {
            let (th, ts, tl) = if idx % (*w as usize) < half { one } else { two };
            let nl = if l < 0.38 {
                tl * (l / 0.38) * 0.85
            } else if l > 0.62 {
                tl + (1. - tl) * ((l - 0.62) / 0.38) * 0.8
            } else {
                tl
            }
            .clamp(0., 1.);
            let [r, g, b] = hsl_to_rgb(th, ts, nl);
            px[0] = r;
            px[1] = g;
            px[2] = b;
        } else if let Some(p) = pal {
            let target = if l > 0.25 {
                blend_rgb(p.border_hi, p.label, 0.35)
            } else {
                p.border_lo
            };
            let tinted = blend_rgb([px[0], px[1], px[2]], target, 0.65);
            px[0] = tinted[0];
            px[1] = tinted[1];
            px[2] = tinted[2];
        }
    }
    let pix = Pixbuf::from_mut_slice(
        pixels,
        gtk::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        *w as i32,
        *h as i32,
        (*w * 4) as i32,
    );
    let _ = c.save();
    if let Some(p) = pal {
        let bg = art
            .and_then(|sheets| pixel(sheets, "main", 244, 98))
            .unwrap_or(p.panel);
        c.set_source_rgb(
            bg[0] as f64 / 255.,
            bg[1] as f64 / 255.,
            bg[2] as f64 / 255.,
        );
        c.move_to(bx + 11., by + 1.);
        c.line_to(bx + 21., by + 11.);
        c.line_to(bx + 11., by + 21.);
        c.line_to(bx + 1., by + 11.);
        c.close_path();
        let _ = c.fill();
    }
    c.set_source_pixbuf(&pix, bx, by);
    c.source().set_filter(cairo::Filter::Nearest);
    c.rectangle(bx, by, *w as f64, *h as f64);
    let _ = c.fill();
    let _ = c.restore();
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn parse_nums(s: &str) -> Vec<i32> {
    s.split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|tok| !tok.is_empty())
        .filter_map(|tok| tok.parse::<i32>().ok())
        .collect()
}

pub fn parse_region_txt(text: &str) -> SkinRegion {
    let mut out = SkinRegion::default();
    let mut section = String::new();
    let mut counts: HashMap<String, Vec<usize>> = HashMap::new();
    let mut points: HashMap<String, Vec<i32>> = HashMap::new();
    for raw in text.lines() {
        let line = raw.split([';', '#']).next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let vals = parse_nums(v);
        if key == "numpoints" {
            counts
                .entry(section.clone())
                .or_default()
                .extend(vals.into_iter().filter(|&n| n >= 3).map(|n| n as usize));
        } else if key == "pointlist" {
            points.entry(section.clone()).or_default().extend(vals);
        }
    }
    let build = |sec: &str| -> Vec<Vec<(i32, i32)>> {
        let Some(ns) = counts.get(sec) else {
            return vec![];
        };
        let Some(pts) = points.get(sec) else {
            return vec![];
        };
        let mut polys = vec![];
        let mut idx = 0usize;
        for &n in ns {
            if idx + n * 2 > pts.len() {
                break;
            }
            let mut poly = Vec::with_capacity(n);
            for k in 0..n {
                poly.push((pts[idx + k * 2], pts[idx + k * 2 + 1]));
            }
            idx += n * 2;
            polys.push(poly);
        }
        polys
    };
    out.normal = build("normal");
    out.windowshade = build("windowshade");
    out.equalizer = build("equalizer");
    out.equalizer_ws = build("equalizerws");
    out
}

pub fn region_from_bytes(bytes: &[u8]) -> SkinRegion {
    let Ok(mut z) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else {
        return SkinRegion::default();
    };
    for i in 0..z.len() {
        let Ok(f) = z.by_index(i) else {
            continue;
        };
        let name = f
            .name()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if name == "region.txt" {
            let mut text = String::new();
            if f.take(512 * 1024).read_to_string(&mut text).is_ok() {
                return parse_region_txt(&text);
            }
        }
    }
    SkinRegion::default()
}

pub fn load_regions(name: &str) -> SkinRegion {
    if name == "Soranix" {
        return SkinRegion::default();
    }
    if let Some((_, data)) = SKINS.iter().find(|(n, _)| *n == name) {
        return region_from_bytes(data);
    }
    if !name.to_lowercase().ends_with(".wsz") || name.contains(['/', '\\']) {
        return SkinRegion::default();
    }
    let path = super::root().join("skins").join(name);
    if let Ok(bytes) = std::fs::read(path) {
        return region_from_bytes(&bytes);
    }
    SkinRegion::default()
}

pub fn build_shape_region(
    polys: &[Vec<(i32, i32)>],
    base_w: i32,
    base_h: i32,
    w: i32,
    h: i32,
) -> Option<cairo::Region> {
    if polys.is_empty() || w <= 0 || h <= 0 || base_w <= 0 || base_h <= 0 {
        return None;
    }
    let mut surface = cairo::ImageSurface::create(cairo::Format::A8, w, h).ok()?;
    {
        let c = cairo::Context::new(&surface).ok()?;
        let sx = w as f64 / base_w as f64;
        let sy = h as f64 / base_h as f64;
        c.set_source_rgba(1., 1., 1., 1.);
        for poly in polys {
            if let Some(&(x0, y0)) = poly.first() {
                c.move_to(x0 as f64 * sx, y0 as f64 * sy);
                for &(x, y) in &poly[1..] {
                    c.line_to(x as f64 * sx, y as f64 * sy);
                }
                c.close_path();
            }
        }
        let _ = c.fill();
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let region = cairo::Region::create();
    let mut any = false;
    for y in 0..h {
        let row = &data[y as usize * stride..y as usize * stride + w as usize];
        let mut x = 0i32;
        while x < w {
            while x < w && row[x as usize] < 128 {
                x += 1;
            }
            let start = x;
            while x < w && row[x as usize] >= 128 {
                x += 1;
            }
            if x > start {
                any = true;
                let _ = region.union_rectangle(&cairo::RectangleInt::new(start, y, x - start, 1));
            }
        }
    }
    any.then_some(region)
}

pub fn palette(art: &Sheets) -> SkinPalette {
    if art.contains_key("genex") {
        let panel = pixel(art, "genex", 52, 0).unwrap_or([0x39, 0x39, 0x52]);
        let field = pixel(art, "genex", 48, 0).unwrap_or([0x00, 0x00, 0x00]);
        let head = pixel(art, "genex", 62, 0).unwrap_or([0x49, 0x49, 0x72]);
        let label = pixel(art, "genex", 64, 0).unwrap_or([0xff, 0xff, 0xff]);
        let selected = pixel(art, "genex", 60, 0).unwrap_or([0x00, 0x00, 0xc6]);
        return SkinPalette {
            panel,
            head,
            field,
            label,
            selected,
            border_hi: shift_rgb(panel, 44),
            border_lo: shift_rgb(panel, -44),
        };
    }
    // Sample frame colors from the skin's own pledit/main bitmaps when genex is absent.
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    let mut best_sat = (0u16, [0x4a, 0x42, 0x38]);
    let sample_from = |key: &str, coords: &[(i32, i32)], sum: &mut [u64; 3], count: &mut u64, best: &mut (u16, [u8; 3])| {
        for &(x, y) in coords {
            if let Some(rgb) = pixel(art, key, x, y) {
                let lum = (rgb[0] as u16 + rgb[1] as u16 + rgb[2] as u16) / 3;
                if (24..=225).contains(&lum) {
                    sum[0] += rgb[0] as u64;
                    sum[1] += rgb[1] as u64;
                    sum[2] += rgb[2] as u64;
                    *count += 1;
                }
                let maxc = rgb[0].max(rgb[1]).max(rgb[2]) as u16;
                let minc = rgb[0].min(rgb[1]).min(rgb[2]) as u16;
                let sat = maxc - minc;
                if sat > best.0 && maxc > 60 {
                    *best = (sat, rgb);
                }
            }
        }
    };
    sample_from(
        "pledit",
        &[(6, 45), (6, 55), (14, 10), (30, 10), (130, 10), (60, 75), (100, 80)],
        &mut sum,
        &mut count,
        &mut best_sat,
    );
    sample_from(
        "main",
        &[(10, 72), (100, 72), (180, 72), (240, 72), (150, 20), (200, 40), (12, 100), (250, 100)],
        &mut sum,
        &mut count,
        &mut best_sat,
    );
    let panel = if count > 0 {
        [
            (sum[0] / count) as u8,
            (sum[1] / count) as u8,
            (sum[2] / count) as u8,
        ]
    } else {
        [0x39, 0x39, 0x52]
    };
    let lum = (panel[0] as u16 * 3 + panel[1] as u16 * 6 + panel[2] as u16) / 10;
    let head = shift_rgb(panel, if lum > 140 { -22 } else { 22 });
    let field = [
        (panel[0] / 7).min(24),
        (panel[1] / 7).min(24),
        (panel[2] / 7).min(24),
    ];
    let label = if lum > 165 {
        [0x18, 0x18, 0x18]
    } else {
        [0xf2, 0xf2, 0xf2]
    };
    let selected = if best_sat.0 >= 30 {
        shift_rgb(best_sat.1, -24)
    } else {
        shift_rgb(panel, 36)
    };
    SkinPalette {
        panel,
        head,
        field,
        label,
        selected,
        border_hi: shift_rgb(panel, 48),
        border_lo: shift_rgb(panel, -48),
    }
}
pub fn skin(bytes: &[u8]) -> Result<Sheets, String> {
    if bytes.len() > 20_000_000 {
        return Err("Skin exceeds 20 MB".into());
    }
    let mut z =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "Invalid WSZ archive")?;
    if z.len() > 512 {
        return Err("Too many skin entries".into());
    }
    let mut map = Sheets::new();
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|_| "Invalid skin file")?;
        let name = f
            .name()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(key) = name
            .strip_suffix(".bmp")
            .or_else(|| name.strip_suffix(".png"))
        else {
            continue;
        };
        let key = if key == "nums_ex" { "numbers" } else { key };
        if ![
            "main", "titlebar", "numbers", "volume", "posbar", "balance", "cbuttons", "shufrep",
            "monoster", "playpaus", "text", "gen", "genex", "pledit", "eqmain",
        ]
        .contains(&key)
            || map.contains_key(key)
        {
            continue;
        }
        let mut buf = vec![];
        f.take(4_000_001)
            .read_to_end(&mut buf)
            .map_err(|_| "Unreadable skin")?;
        if buf.len() > 4_000_000 {
            return Err("Oversized skin sheet".into());
        }
        let pix = decode(&buf, 1024).ok_or("Invalid bitmap")?;
        map.insert(key.into(), pix);
    }
    if !map
        .get("main")
        .is_some_and(|p| p.width() >= 275 && p.height() >= 116)
    {
        return Err("Expected a classic Winamp skin".into());
    }
    Ok(map)
}
pub fn decode_pixbuf_fallback(data: &[u8], max_size: i32) -> Option<Pixbuf> {
    use gtk::gdk_pixbuf::prelude::PixbufLoaderExt;
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.write(data).ok()?;
    loader.close().ok()?;
    let pix = loader.pixbuf()?;
    if pix.width() > max_size || pix.height() > max_size {
        let scale = max_size as f64 / pix.width().max(pix.height()) as f64;
        let nw = (pix.width() as f64 * scale).round().max(1.) as i32;
        let nh = (pix.height() as f64 * scale).round().max(1.) as i32;
        return pix.scale_simple(nw, nh, gtk::gdk_pixbuf::InterpType::Bilinear);
    }
    Some(pix)
}
pub fn decode_square_fallback(data: &[u8], side: i32) -> Option<Pixbuf> {
    use gtk::gdk_pixbuf::prelude::PixbufLoaderExt;
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.write(data).ok()?;
    loader.close().ok()?;
    let pix = loader.pixbuf()?;
    pix.scale_simple(side, side, gtk::gdk_pixbuf::InterpType::Bilinear)
}
pub fn decode(data: &[u8], size: u32) -> Option<Pixbuf> {
    if let Ok(mut reader) = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()
    {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(size);
        limits.max_image_height = Some(size);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        if let Ok(decoded) = reader.decode() {
            let img = decoded.into_rgb8();
            let (w, h) = img.dimensions();
            return Some(Pixbuf::from_mut_slice(
                img.into_raw(),
                gtk::gdk_pixbuf::Colorspace::Rgb,
                false,
                8,
                w as i32,
                h as i32,
                (w * 3) as i32,
            ));
        }
    }
    decode_pixbuf_fallback(data, size as i32)
}
pub fn pixel(art: &Sheets, key: &str, x: i32, y: i32) -> Option<[u8; 3]> {
    let p = art.get(key)?;
    if p.width() <= x || p.height() <= y {
        return None;
    }
    let i = (p.rowstride() * y + p.n_channels() * x) as usize;
    p.read_pixel_bytes()[i..i + 3].try_into().ok()
}
pub fn accent(c: &cairo::Context, service: usize) {
    let v = u32::from_str_radix(&services::COLORS[service][1..], 16).unwrap();
    c.set_source_rgb(
        (v >> 16) as f64 / 255.,
        ((v >> 8) & 255) as f64 / 255.,
        (v & 255) as f64 / 255.,
    );
}
pub(super) fn display(c: &cairo::Context, text: &str, mut x: i32, y: i32) {
    if text
        .chars()
        .any(|ch| font::glyph(ch.to_ascii_uppercase()).is_none())
    {
        c.set_font_size(8.);
        c.move_to(x as f64, y as f64 + 5.);
        let _ = c.show_text(text);
        return;
    }
    for ch in text.chars() {
        let rows = font::glyph(ch.to_ascii_uppercase()).unwrap();
        for (j, row) in rows.split('|').enumerate() {
            for (i, b) in row.bytes().enumerate() {
                if b == b'#' {
                    c.rectangle(x as f64 + i as f64, y as f64 + j as f64, 1., 1.)
                }
            }
        }
        x += rows.find('|').unwrap_or(3) as i32 + 1;
    }
    let _ = c.fill();
}
pub fn blitter<'a>(
    art: &'a Sheets,
    c: &'a cairo::Context,
) -> impl Fn(&str, i32, i32, i32, i32, i32, i32) + 'a {
    move |key, sx, sy, w, h, x, y| {
        if let Some(p) = art.get(key) {
            c.set_source_pixbuf(p, (x - sx) as f64, (y - sy) as f64);
            c.source().set_filter(cairo::Filter::Nearest);
            c.rectangle(x as f64, y as f64, w as f64, h as f64);
            let _ = c.fill();
        }
    }
}
impl Player {
    pub fn draw(&self, c: &cairo::Context) {
        c.scale(2., 2.);
        let blit = blitter(&self.art, c);
        if self.shaded {
            blit("titlebar", 27, 29, 275, 14, 0, 0);
            accent(c, self.service);
            self.marquee(c, 80, 4, 154);
            return;
        }
        if self.classic {
            return super::classic::player(self, c);
        }
        blit("main", 0, 0, 275, 116, 0, 0);
        blit("titlebar", 27, 0, 275, 14, 0, 0);

        blit("cbuttons", 0, 0, 114, 18, 16, 88);
        blit("cbuttons", 114, 0, 22, 16, 136, 89);
        blit(
            "shufrep",
            28,
            if self.queue.shuffle { 30 } else { 0 },
            46,
            15,
            164,
            89,
        );
        blit(
            "shufrep",
            0,
            if self.queue.repeat { 30 } else { 0 },
            28,
            15,
            210,
            89,
        );
        blit(
            "shufrep",
            0,
            if self.eq_visible { 73 } else { 61 },
            23,
            12,
            219,
            58,
        );
        blit(
            "shufrep",
            23,
            if self.list_visible { 73 } else { 61 },
            23,
            12,
            242,
            58,
        );
        blit(
            "monoster",
            29,
            if self.mono && self.state() != State::Null {
                0
            } else {
                12
            },
            27,
            12,
            212,
            41,
        );
        blit(
            "monoster",
            0,
            if !self.mono && self.state() != State::Null {
                0
            } else {
                12
            },
            29,
            12,
            239,
            41,
        );
        if self.state() != State::Null {
            let x = if self.mono { 225. } else { 253. };
            let glow = cairo::RadialGradient::new(0., 0., 0., 0., 0., 1.);
            glow.add_color_stop_rgba(0., 0.3, 1., 0.2, 0.24);
            glow.add_color_stop_rgba(1., 0., 1., 0., 0.);
            let _ = c.save();
            c.translate(x, 47.);
            c.scale(17., 7.);
            let _ = c.set_source(&glow);
            c.rectangle(-1., -1., 2., 2.);
            let _ = c.fill();
            let _ = c.restore();
        }
        blit(
            "volume",
            0,
            (self.vol * 27.).round() as i32 * 15,
            68,
            13,
            107,
            57,
        );
        blit("volume", 15, 422, 14, 11, 107 + (self.vol * 54.) as i32, 58);
        blit(
            "balance",
            9,
            (self.balance.abs() * 27.) as i32 * 15,
            38,
            13,
            177,
            57,
        );
        blit(
            "balance",
            15,
            422,
            14,
            11,
            189 + (12. * self.balance) as i32,
            58,
        );
        if self.logo {
            draw_pixel_logo(c, self.service, Some(&self.art), Some(palette(&self.art)));
        }
        let (pos, len) = self.time();
        let s = ((if self.remaining && len > 1 {
            len.saturating_sub(pos)
        } else {
            pos
        }) / 1000000000) as i32;
        if self.queue.current().is_some() {
            blit("posbar", 0, 0, 248, 10, 16, 72);
            blit(
                "posbar",
                248,
                0,
                29,
                10,
                16 + (219. * pos as f64 / len as f64).min(219.) as i32,
                72,
            );
        }
        blit(
            "playpaus",
            match self.state() {
                State::Playing => 0,
                State::Paused => 9,
                _ => 18,
            },
            0,
            9,
            9,
            24,
            28,
        );
        if self.state() != State::Null {
            for (x, d) in [
                (48, s / 600 % 10),
                (60, s / 60 % 10),
                (78, s / 10 % 6),
                (90, s % 10),
            ] {
                blit("numbers", d * 9, 0, 9, 13, x, 26);
            }
        }
        accent(c, self.service);
        if self.kbps > 0 {
            display(c, &self.kbps.to_string(), 112, 44)
        }
        if self.khz > 0 {
            display(c, &self.khz.to_string(), 157, 44)
        }
        self.mini_spectrum(c);
        self.marquee(c, 112, 27, 150);
    }
}
#[test]
fn embedded_skins_have_a_face_clock_and_controls() {
    for (name, data) in SKINS {
        let art = skin(data).unwrap();
        for key in ["main", "cbuttons", "numbers", "shufrep", "volume", "posbar"] {
            assert!(art.contains_key(key), "{name}: {key}");
        }
        assert_eq!((art["main"].width(), art["main"].height()), (275, 116));
        assert!(art.contains_key("eqmain"));
    }
}

pub fn playlist(p: &Player, c: &cairo::Context, width: i32, footer: i32) {
    c.scale(2., 2.);
    if p.classic {
        return super::classic::playlist(p, c, width, footer);
    }
    let b = blitter(&p.art, c);
    for x in (0..width).step_by(25) {
        b("pledit", 127, 0, 25, 20, x, 0)
    }
    b("pledit", 0, 0, 25, 20, 0, 0);
    b("pledit", 153, 0, 25, 20, width - 25, 0);
    b("pledit", 26, 0, 100, 20, (width - 100) / 2, 0);

    for y in (20..footer).step_by(29) {
        b("pledit", 0, 42, 12, 29, 0, y);
        b("pledit", 31, 42, 20, 29, width - 20, y)
    }
    b("pledit", 0, 72, 125, 38, 0, footer);
    b("pledit", 126, 72, 150, 38, width - 150, footer);
    accent(c, p.service);
    let seconds = p.queue.tracks.iter().map(|t| t.dur / 1000).sum::<u64>();
    center_display(
        c,
        &format!(
            "{} / {}:{:02}",
            p.queue.tracks.len(),
            seconds / 60,
            seconds % 60
        ),
        width - 145,
        footer + 8,
        92,
        10,
    );
    let now = p.time().0 / 1_000_000_000;
    // The skin embeds its own colon. Clear it before drawing the complete clock.
    c.set_source_rgb(0., 0., 0.);
    c.rectangle((width - 87) as f64, (footer + 22) as f64, 34., 8.);
    let _ = c.fill();
    accent(c, p.service);
    center_display(
        c,
        &format!("{:02}:{:02}", now / 60, now % 60),
        width - 87,
        footer + 22,
        34,
        8,
    );
}
pub fn equalizer(p: &Player, c: &cairo::Context) {
    c.scale(2., 2.);
    if p.classic {
        return super::classic::equalizer(p, c);
    }
    let b = blitter(&p.art, c);
    b("eqmain", 0, 0, 275, 116, 0, 0);
    b("eqmain", 0, 134, 275, 14, 0, 0);

    b(
        "eqmain",
        if p.enabled { 69 } else { 10 },
        119,
        26,
        12,
        14,
        18,
    );
    b("eqmain", if p.auto { 95 } else { 36 }, 119, 32, 12, 40, 18);
    b("eqmain", 224, 164, 44, 12, 217, 18);
    b("eqmain", 0, 294, 113, 19, 86, 17);
    for (i, x) in sliders().enumerate() {
        let v = p.gains[i];
        let slot = ((12. - v) * 27. / 24.).round() as i32;
        b(
            "eqmain",
            13 + 15 * (slot % 14),
            164 + 65 * (slot / 14),
            14,
            63,
            x,
            38,
        );
        b(
            "eqmain",
            0,
            164,
            11,
            11,
            x + 1,
            38 + ((12. - v) * 52. / 24.) as i32,
        );
    }
    accent(c, p.service);
    c.set_line_width(1.);
    for i in 1..11 {
        c.line_to(86. + (i - 1) as f64 * 12.4, 26. - p.gains[i] * 0.7)
    }
    let _ = c.stroke();
}
pub fn sliders() -> impl Iterator<Item = i32> {
    std::iter::once(21).chain((0..10).map(|i| 78 + i * 18))
}
pub fn load(name: &str) -> Result<Sheets, String> {
    if name == "Soranix" {
        return skin(SKINS[0].1);
    }
    if let Some((_, data)) = SKINS.iter().find(|(n, _)| *n == name) {
        return skin(data);
    }
    if !name.to_lowercase().ends_with(".wsz") || name.contains(['/', '\\']) {
        return Err("Invalid skin name".into());
    }
    let path = super::root().join("skins").join(name);
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 20_000_000)
    {
        return Err("Choose a skin up to 20 MB".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "Cannot read skin")?;
    skin(&bytes)
}

impl Player {
    pub fn marquee(&self, c: &cairo::Context, x: i32, y: i32, width: i32) {
        let mut title = self.caption().replace('–', "-").to_uppercase();
        if let Some(i) = self.queue.index() {
            title = format!("{}. {}", i + 1, title);
            let dur = self.queue.current().map_or(0, |t| t.dur);
            if dur > 0 {
                title.push_str(&format!(" ({})", super::ui::duration(dur)))
            }
        }
        let _ = c.save();
        c.rectangle(x as f64, (y - 2) as f64, width as f64, 10.);
        c.clip();
        c.set_font_size(8.);
        let measure = |s: &str| -> i32 {
            if s.chars().all(|ch| font::glyph(ch).is_some()) {
                s.chars()
                    .map(|ch| font::glyph(ch).unwrap().find('|').unwrap_or(3) as i32 + 1)
                    .sum()
            } else {
                c.text_extents(s).map_or(1, |e| e.x_advance().ceil() as i32)
            }
        };
        if measure(&title) > width {
            title.push_str("  ***  ");
            let len = measure(&title).max(1);
            let start = x - (self.scroll_start.elapsed().as_millis() / 140 % len as u128) as i32;
            for pos in [start, start + len] {
                display(c, &title, pos, y);
            }
        } else {
            display(c, &title, x, y)
        }
        let _ = c.restore();
    }
    pub fn mini_spectrum(&self, c: &cairo::Context) {
        if self.mini_vis == 2 || self.state() == State::Null {
            return;
        }
        let _ = c.save();
        c.rectangle(24., 43., 76., 18.);
        c.clip();
        if self.mini_vis == 1 {
            let wave = self.a.wave.lock().unwrap();
            for x in 0..75 {
                let v = wave.get(x * wave.len() / 75).copied().unwrap_or_default();
                c.rectangle((24 + x) as f64, 52. - (v * 13.).round() as f64, 1., 1.);
            }
            let _ = c.fill();
        } else {
            let grad = cairo::LinearGradient::new(0., 44., 0., 61.);
            for (t, r, g, b) in [
                (0., 0.25, 0.35, 1.),
                (0.4, 0.95, 0.6, 1.),
                (1., 1., 0.05, 0.22),
            ] {
                grad.add_color_stop_rgb(t, r, g, b)
            }
            let _ = c.set_source(&grad);
            for (i, b) in self.meter.bars.iter().enumerate() {
                let h = (b * 17.).round() as f64;
                c.rectangle(24. + i as f64 * 4., 61. - h, 3., h);
            }
            let _ = c.fill();
            c.set_source_rgb(0.98, 0.85, 0.75);
            for (i, peak) in self.meter.peaks.iter().enumerate() {
                if *peak > 0.02 {
                    c.rectangle(
                        24. + i as f64 * 4.,
                        60. - (peak * 17.).round() as f64,
                        3.,
                        1.,
                    );
                }
            }
            let _ = c.fill();
        }
        let _ = c.restore();
    }
}

pub(super) fn center_display(
    c: &cairo::Context,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    let len = glyph_width(text);
    let _ = c.save();
    c.rectangle(x as f64, y as f64, width as f64, height as f64);
    c.clip();
    display(c, text, x + (width - len) / 2, y + (height - 5) / 2);
    let _ = c.restore();
}
pub(super) fn options(c: &cairo::Context, top: bool, double: bool) {
    c.set_source_rgb(0.18, 0.19, 0.26);
    c.rectangle(10., 24., 9., 38.);
    let _ = c.fill();
    for (i, letter) in ["O", "A", "I", "D", "V"].iter().enumerate() {
        if (i == 1 && top) || (i == 3 && double) {
            c.set_source_rgb(0.3, 1., 0.25)
        } else {
            c.set_source_rgb(0.74, 0.76, 0.87)
        }
        center_display(c, letter, 10, 24 + i as i32 * 38 / 5, 9, 8)
    }
}

pub(super) fn glyph_width(text: &str) -> i32 {
    text.chars()
        .filter_map(font::glyph)
        .map(|g| g.find('|').unwrap_or(3) as i32 + 1)
        .sum::<i32>()
        .saturating_sub(1)
        .max(0)
}

#[test]
fn region_txt_parses_normal_and_equalizer_polygons() {
    let reg = parse_region_txt(
        "; sample\n[Normal]\nNumPoints=4\nPointList=0,0, 275,0, 275,116, 0,116\n[Equalizer]\nNumPoints=3\nPointList=0,0, 100,0, 50,50\n",
    );
    assert_eq!(reg.normal.len(), 1);
    assert_eq!(reg.normal[0].len(), 4);
    assert_eq!(reg.equalizer.len(), 1);
    assert_eq!(reg.equalizer[0], vec![(0, 0), (100, 0), (50, 50)]);
    let shape = build_shape_region(&reg.normal, 275, 116, 550, 232).unwrap();
    assert!(shape.contains_point(275, 116));
    assert!(!shape.contains_point(600, 116));
}
#[test]
fn pixel_badge_asset_decodes_cleanly() {
    let (w, h, data) = badge_rgba().expect("embedded badge.png");
    assert_eq!((*w, *h), (22, 22));
    assert_eq!(data.len(), 22 * 22 * 4);
    let classic = skin(SKINS[0].1).unwrap();
    let bolt = sample_bolt_rgb(Some(&classic), palette(&classic));
    // Classic default skin should produce a warm golden-yellow bolt (R > B, G > B).
    assert!(bolt[0] > bolt[2] + 60 && bolt[1] > bolt[2] + 40, "got {bolt:?}");
}
#[test]
fn bitmap_width_uses_variable_glyphs_and_excludes_trailing_spacing() {
    assert_eq!(glyph_width(""), 0);
    assert_eq!(glyph_width("00"), 7);
    assert!(glyph_width("COMMENTS") > glyph_width("LYRICS"));
}
