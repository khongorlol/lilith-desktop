//! Everything drawn over her on Linux / macOS, on the CPU (tiny-skia shapes, cosmic-text text with the system's
//! fonts and their fallbacks): the speech bubble and chips (gfx.rs bubble), the poof sparkles, and, inside her own
//! window, what Windows shows in small windows of their own: the right-click bar, the wheel's level pill, the chat
//! box and the first-run / permission cards. One premultiplied RGBA pixmap per frame, drawn on top by gpu.rs.
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use tiny_skia::{FillRule, GradientStop, Mask, Paint, PathBuilder, Pixmap, Point, RadialGradient, Rect, Shader, SpreadMode, Transform};

/// One sparkle this frame (index.html .spk / .spk.dot): centre px, size px, rotation deg, opacity.
pub struct Spark { pub x: f32, pub y: f32, pub size: f32, pub rot: f32, pub opacity: f32, pub dot: bool }

/// The speech bubble as pet.js styles it: white, rounded, a dark offset shadow, ink text, centred over her head.
pub struct Bubble<'a> { pub text: &'a str, pub bottom: f32, pub opacity: f32, pub dpi: f32, pub chips: &'a [&'a str], pub action: bool, pub scroll: f32 }

/// Where the bubble and its chips landed (window px: left, top, right, bottom), for clicks.
/// Chips scrolled out of view are `[0.0; 4]`; max_scroll > 0 means the chip list scrolls (px), row is one row's step.
#[derive(Clone, Debug, Default)]
pub struct BubbleHit { pub rect: [f32; 4], pub chips: Vec<[f32; 4]>, pub max_scroll: f32, pub row: f32 }

pub fn inside(r: &[f32; 4], x: f32, y: f32) -> bool { x >= r[0] && x < r[2] && y >= r[1] && y < r[3] }

const INK: u32 = 0x3a2f3f;
const WHITE: u32 = 0xffffff;
// the bar / pill (index.html #bar): rgba(24,22,31,.9), #3b3745 edge, #49434f divider, #e4e0eb ink
const BAR_BG: u32 = 0x18161f;
const BAR_EDGE: u32 = 0x3b3745;
const BAR_DIV: u32 = 0x49434f;
const BAR_INK: u32 = 0xe4e0eb;
pub const BAR_ACTIONS: [&str; 5] = ["claude", "chatgpt", "music-prev", "music-toggle", "music-next"];
/// Spotify is playing: the middle music button shows pause, else play.
pub static PLAYING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub struct Ui { fs: FontSystem, cache: SwashCache, pub pix: Pixmap, pub used: bool }

fn rgba(c: u32, a: f32) -> tiny_skia::Color { tiny_skia::Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, (a.clamp(0.0, 1.0) * 255.0) as u8) }

fn rrect(l: f32, t: f32, r: f32, b: f32, rad: f32) -> Option<tiny_skia::Path> {
    let rad = rad.min((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
    let k = rad * 0.4477;   // cubic approximation of a quarter circle
    let mut p = PathBuilder::new();
    p.move_to(l + rad, t);
    p.line_to(r - rad, t);
    p.cubic_to(r - k, t, r, t + k, r, t + rad);
    p.line_to(r, b - rad);
    p.cubic_to(r, b - k, r - k, b, r - rad, b);
    p.line_to(l + rad, b);
    p.cubic_to(l + k, b, l, b - k, l, b - rad);
    p.line_to(l, t + rad);
    p.cubic_to(l, t + k, l + k, t, l + rad, t);
    p.close();
    p.finish()
}

/// A text block laid out for drawing: its buffer and size.
pub struct Text { buf: Buffer, pub w: f32, pub h: f32 }

impl Ui {
    pub fn new() -> Ui { Ui { fs: FontSystem::new(), cache: SwashCache::new(), pix: Pixmap::new(1, 1).unwrap(), used: false } }

    /// A new frame at the window's size, transparent.
    pub fn begin(&mut self, w: u32, h: u32) {
        if (self.pix.width(), self.pix.height()) != (w.max(1), h.max(1)) { self.pix = Pixmap::new(w.max(1), h.max(1)).unwrap(); }
        else if self.used { self.pix.fill(tiny_skia::Color::TRANSPARENT); }
        self.used = false;
    }

    pub fn text(&mut self, s: &str, size: f32, line: f32, max_w: Option<f32>) -> Text {
        let mut buf = Buffer::new(&mut self.fs, Metrics::new(size, line));
        buf.set_wrap(if max_w.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        buf.set_size(max_w, None);
        buf.set_text(s, &Attrs::new().family(Family::SansSerif), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.fs, false);
        let (mut w, mut h) = (0f32, 0f32);
        for r in buf.layout_runs() { w = w.max(r.line_w); h = h.max(r.line_top + r.line_height); }
        Text { buf, w, h }
    }

    /// x of the end of the text (the chat box caret).
    pub fn text_end(t: &Text) -> f32 { t.buf.layout_runs().last().map_or(0.0, |r| r.line_w) }

    pub fn draw_text(&mut self, t: &mut Text, x: f32, y: f32, color: u32, opacity: f32, clip: Option<[f32; 4]>) {
        self.used = true;
        let (pw, ph) = (self.pix.width() as i32, self.pix.height() as i32);
        let clip = clip.unwrap_or([0.0, 0.0, pw as f32, ph as f32]);
        let (cx0, cy0, cx1, cy1) = (clip[0].max(0.0) as i32, clip[1].max(0.0) as i32, (clip[2] as i32).min(pw), (clip[3] as i32).min(ph));
        let data = self.pix.data_mut();
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        t.buf.draw(&mut self.fs, &mut self.cache, Color::rgb((color >> 16) as u8, (color >> 8) as u8, color as u8), |gx, gy, gw, gh, c| {
            let a = c.a() as f32 / 255.0 * opacity;
            if a <= 0.0 { return; }
            for yy in oy + gy..oy + gy + gh as i32 { for xx in ox + gx..ox + gx + gw as i32 {
                if xx < cx0 || xx >= cx1 || yy < cy0 || yy >= cy1 { continue; }
                let i = ((yy * pw + xx) * 4) as usize;
                let src = [c.r() as f32 * a, c.g() as f32 * a, c.b() as f32 * a, 255.0 * a];
                for k in 0..4 { data[i + k] = (src[k] + data[i + k] as f32 * (1.0 - a)).round().min(255.0) as u8; }
            } }
        });
    }

    fn fill(&mut self, path: Option<tiny_skia::Path>, c: u32, a: f32, mask: Option<&Mask>) {
        let Some(path) = path else { return };
        self.used = true;
        let mut paint = Paint::default();
        paint.set_color(rgba(c, a));
        paint.anti_alias = true;
        self.pix.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), mask);
    }
    fn rect_mask(&self, r: [f32; 4]) -> Option<Mask> {
        let mut m = Mask::new(self.pix.width(), self.pix.height())?;
        m.fill_path(&PathBuilder::from_rect(Rect::from_ltrb(r[0], r[1], r[2], r[3])?), FillRule::Winding, false, Transform::identity());
        Some(m)
    }

    /// The poof sparkles (pet.js poof): 4-point stars in a white-pink-blue gradient with a glow, and soft dots.
    pub fn sparks(&mut self, list: &[Spark]) {
        if list.is_empty() { return; }
        self.used = true;
        let stop = |p: f32, r: f32, g: f32, b: f32, a: f32, op: f32| GradientStop::new(p, tiny_skia::Color::from_rgba(r, g, b, a * op).unwrap());
        let star_pts = [(50.0, 0.0), (60.0, 40.0), (100.0, 50.0), (60.0, 60.0), (50.0, 100.0), (40.0, 60.0), (0.0, 50.0), (40.0, 40.0)].map(|(x, y): (f32, f32)| (x / 100.0 - 0.5, y / 100.0 - 0.5));
        let mut sb = PathBuilder::new();
        sb.move_to(star_pts[0].0, star_pts[0].1);
        for p in &star_pts[1..] { sb.line_to(p.0, p.1); }
        sb.close();
        let star = sb.finish().unwrap();
        let circle = PathBuilder::from_circle(0.0, 0.0, 0.7071).unwrap();
        let grad = |stops: Vec<GradientStop>| -> Shader<'static> {
                        RadialGradient::new(Point::from_xy(0.0, 0.0), 0.0, Point::from_xy(0.0, 0.0), 0.7071, stops, SpreadMode::Pad, Transform::identity()).unwrap_or(Shader::SolidColor(tiny_skia::Color::WHITE))
        };
        for k in list {
            let t = Transform::from_scale(k.size, k.size).post_rotate(k.rot).post_translate(k.x, k.y);
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            if k.dot {
                paint.shader = grad(vec![stop(0.0, 1.0, 1.0, 1.0, 0.95, k.opacity), stop(0.25, 1.0, 1.0, 1.0, 0.95, k.opacity), stop(0.5, 1.0, 0.745, 0.882, 0.5, k.opacity), stop(0.72, 1.0, 0.745, 0.882, 0.0, k.opacity)]);
                self.pix.fill_path(&circle, &paint, FillRule::Winding, t, None);
            } else {
                paint.shader = grad(vec![stop(0.0, 1.0, 1.0, 1.0, 0.55, k.opacity), stop(0.7, 1.0, 1.0, 1.0, 0.0, k.opacity)]);   // drop-shadow(0 0 3px #fff)
                self.pix.fill_path(&circle, &paint, FillRule::Winding, t, None);
                paint.shader = grad(vec![stop(0.0, 1.0, 1.0, 1.0, 1.0, k.opacity), stop(0.35, 1.0, 1.0, 1.0, 1.0, k.opacity), stop(0.6, 1.0, 0.827, 0.918, 1.0, k.opacity), stop(1.0, 0.722, 0.827, 1.0, 1.0, k.opacity)]);
                self.pix.fill_path(&star, &paint, FillRule::Winding, t, None);
            }
        }
    }

    /// The speech bubble and its chips (the same layout as gfx.rs bubble). bottom: px y its bottom edge sits at.
    pub fn bubble(&mut self, b: &Bubble) -> BubbleHit {
        let (w, h) = (self.pix.width() as f32, self.pix.height() as f32);
        let size = (w / b.dpi * 0.044).clamp(10.0, 15.0) * b.dpi;   // clamp(10px, 4.4vw, 15px)
        let (padx, pady) = (14.0 * b.dpi, 7.0 * b.dpi);
        let max_in = w * 0.92 - 2.0 * padx;
        let mut text = self.text(b.text, size, size * 1.4, Some(max_in));
        text.h = text.h.min(h * 0.45);
        let (cpx, cpy, gap) = (7.0 * b.dpi, 2.5 * b.dpi, 4.0 * b.dpi);
        let cs = (size * 0.82).max(9.0 * b.dpi);
        let mut chip_lay: Vec<(Text, f32, f32)> = b.chips.iter().map(|c| { let t = self.text(c, cs, cs * 1.25, None); let (tw, th) = (t.w, t.h); (t, tw + 2.0 * cpx, th + 2.0 * cpy) }).collect();
        let mut place = vec![];
        let (mut x, mut y, mut row_h, mut chips_w) = (0.0f32, text.h + if b.chips.is_empty() { 0.0 } else { 7.0 * b.dpi }, 0.0f32, 0.0f32);
        for (_, cw, ch) in &chip_lay {
            if x > 0.0 && x + cw > max_in - 6.0 * b.dpi { x = 0.0; y += row_h + gap; row_h = 0.0; }
            place.push((x, y));
            x += cw + gap; row_h = row_h.max(*ch); chips_w = chips_w.max(x - gap);
        }
        let chips_top = text.h + 7.0 * b.dpi;
        let step = chip_lay.first().map_or(0.0, |c| c.2 + gap);
        let all_h = if chip_lay.is_empty() { 0.0 } else { y + row_h - chips_top };
        let room = b.bottom - 4.0 * b.dpi - 2.0 * pady - chips_top;
        let view_h = all_h.min(3.0 * step - gap).min(room.max(step - gap));
        let max_scroll = (all_h - view_h).max(0.0);
        let scroll = b.scroll.clamp(0.0, max_scroll);
        let bar_w = if max_scroll > 0.0 { 6.0 * b.dpi } else { 0.0 };
        let content_h = if chip_lay.is_empty() { text.h } else { chips_top + view_h };
        let (bw, bh) = (text.w.max(chips_w + bar_w) + 2.0 * padx, (content_h + 2.0 * pady).min(h * 0.45));
        let left = ((w - bw) / 2.0).round();
        let top = (b.bottom - bh).max(4.0 * b.dpi).round();
        let mut hit = BubbleHit { rect: [left, top, left + bw, top + bh], chips: vec![], max_scroll, row: step };
        let rad = 14.0 * b.dpi;
        self.fill(rrect(left, top + 3.0 * b.dpi, left + bw, top + bh + 3.0 * b.dpi, rad), 0x151326, b.opacity, None);
        self.fill(rrect(left, top, left + bw, top + bh, rad), WHITE, b.opacity, None);
        let clip = [left, top, left + bw, top + bh];
        self.draw_text(&mut text, left + padx, top + pady, INK, b.opacity, Some(clip));
        if b.action {   // #bubble.action: a red rule along the bottom says it's clickable
            let m = self.rect_mask(clip);
            self.fill(rrect(left, top + bh - 3.0 * b.dpi, left + bw, top + bh, 0.0), 0xb5163a, b.opacity, m.as_ref());
        }
        let (vt, vb) = (top + pady + chips_top, top + pady + chips_top + view_h);
        let mask = (!chip_lay.is_empty()).then(|| self.rect_mask([left, vt - 1.0, left + bw, vb + 1.0])).flatten();
        for ((t, cw, ch), (cx, cy)) in chip_lay.iter_mut().zip(&place) {
            let r = [left + padx + cx, top + pady + cy - scroll, left + padx + cx + *cw, top + pady + cy + *ch - scroll];
            if r[3] <= vt || r[1] >= vb { hit.chips.push([0.0; 4]); continue; }
            let cr = 4.0 * b.dpi;
            self.fill(rrect(r[0], r[1], r[2], r[3], cr), 0x171722, b.opacity, mask.as_ref());   // 1 px edge, then the white fill inside it
            self.fill(rrect(r[0] + b.dpi, r[1] + b.dpi, r[2] - b.dpi, r[3] - b.dpi, cr - b.dpi), WHITE, b.opacity, mask.as_ref());
            self.draw_text(t, r[0] + cpx, r[1] + cpy, INK, b.opacity, Some([r[0], vt - 1.0, r[2], vb + 1.0]));
            hit.chips.push([r[0], r[1].max(vt), r[2], r[3].min(vb)]);
        }
        if max_scroll > 0.0 {   // a thin scroll track and thumb at the right edge of the chip list
            let (x1, x0) = (left + bw - padx * 0.45, left + bw - padx * 0.45 - 3.0 * b.dpi);
            let th = (view_h * view_h / all_h).max(10.0 * b.dpi);
            let ty = vt + (view_h - th) * scroll / max_scroll;
            self.fill(rrect(x0, vt, x1, vb, 1.5 * b.dpi), INK, 0.15 * b.opacity, None);
            self.fill(rrect(x0, ty, x1, ty + th, 1.5 * b.dpi), INK, b.opacity, None);
        }
        hit
    }

    /// 1.0's dark pill (index.html #bar): Claude, GPT | prev, play/pause, next. Centred on cx, bottom at `bottom`.
    /// Returns the whole bar and each button (BAR_ACTIONS order).
    pub fn bar(&mut self, cx: f32, bottom: f32, dpi: f32, hot: Option<usize>) -> ([f32; 4], Vec<[f32; 4]>) {
        let px = |v: f32| (v * dpi).round();
        let size = 12.0 * dpi;
        let mut labels: Vec<Text> = ["Claude", "GPT"].iter().map(|l| self.text(l, size, size * 1.3, None)).collect();
        let widths = [labels[0].w + px(10.0), labels[1].w + px(10.0), px(22.0), px(22.0), px(22.0)].map(|v| v.max(px(22.0)));
        let (edge, gap, top_in, bh) = (px(1.0), px(2.0), px(1.0) + px(2.0), px(24.0));
        let mut left = edge + px(5.0);
        let mut rel = vec![];
        let mut divider = 0.0;
        for (i, &wd) in widths.iter().enumerate() {
            if i == 2 { left += px(2.0); divider = left; left += px(1.0).max(1.0) + px(2.0) + gap; }
            rel.push((left, wd));
            left += wd + gap;
        }
        let (ww, hh) = (left - gap + px(5.0) + edge, bh + 2.0 * top_in);
        let (x0, y0) = ((cx - ww / 2.0).round(), (bottom - hh).round());
        self.fill(rrect(x0, y0, x0 + ww, y0 + hh, hh / 2.0), BAR_EDGE, 0.9, None);
        self.fill(rrect(x0 + edge, y0 + edge, x0 + ww - edge, y0 + hh - edge, hh / 2.0 - edge), BAR_BG, 0.9, None);
        let mut rects = vec![];
        for (i, (l, wd)) in rel.into_iter().enumerate() {
            let r = [x0 + l, y0 + top_in, x0 + l + wd, y0 + top_in + bh];
            if hot == Some(i) { self.fill(rrect(r[0], r[1], r[2], r[3], px(6.0)), 0xffffff, 0.09, None); }
            let ink = if hot == Some(i) { WHITE } else { BAR_INK };
            if i < 2 {
                let (tx, ty) = (r[0] + (wd - labels[i].w) / 2.0, r[1] + (bh - labels[i].h) / 2.0);
                self.draw_text(&mut labels[i], tx, ty, ink, 1.0, None);
            } else {
                // the 1.0 toolbar's 16-unit SVG icons: bars and triangles
                let s = 11.0 * dpi / 16.0;
                let (ox, oy) = ((r[0] + r[2]) / 2.0 - 5.5 * dpi, (r[1] + r[3]) / 2.0 - 5.5 * dpi);
                let p = |x: f32, y: f32| (ox + x * s, oy + y * s);
                let (bars, tris): (&[(f32, f32)], &[[(f32, f32); 3]]) = match BAR_ACTIONS[i] {
                    "music-prev" => (&[(2.0, 4.0)], &[[(14.0, 2.0), (14.0, 14.0), (5.0, 8.0)]]),
                    "music-toggle" if PLAYING.load(std::sync::atomic::Ordering::SeqCst) => (&[(3.0, 6.0), (10.0, 13.0)], &[]),
                    "music-toggle" => (&[], &[[(3.0, 2.0), (3.0, 14.0), (13.0, 8.0)]]),
                    _ => (&[(12.0, 14.0)], &[[(2.0, 2.0), (2.0, 14.0), (11.0, 8.0)]]),
                };
                for &(a, b2) in bars { let (p0, p1) = (p(a, 2.0), p(b2, 14.0)); self.fill(Rect::from_ltrb(p0.0, p0.1, p1.0, p1.1).map(PathBuilder::from_rect), ink, 1.0, None); }
                for t in tris {
                    let mut pb = PathBuilder::new();
                    let q = t.map(|(x, y)| p(x, y));
                    pb.move_to(q[0].0, q[0].1); pb.line_to(q[1].0, q[1].1); pb.line_to(q[2].0, q[2].1); pb.close();
                    self.fill(pb.finish(), ink, 1.0, None);
                }
            }
            rects.push(r);
        }
        let dy = y0 + top_in + (bh - px(15.0)) / 2.0;
        self.fill(Rect::from_xywh(x0 + divider, dy, px(1.0).max(1.0), px(15.0)).map(PathBuilder::from_rect), BAR_DIV, 1.0, None);
        ([x0, y0, x0 + ww, y0 + hh], rects)
    }

    /// The wheel's level pill: "Voice 70%" and a 4 px track filled to frac. Centred on cx, bottom at `bottom`.
    pub fn pill(&mut self, cx: f32, bottom: f32, dpi: f32, label: &str, frac: f32, opacity: f32) {
        let px = |v: f32| (v * dpi).round();
        let w = px(176.0).min(self.pix.width() as f32 - 4.0);
        let hh = px(30.0);
        let (x0, y0) = ((cx - w / 2.0).round(), (bottom - hh).round());
        self.fill(rrect(x0, y0, x0 + w, y0 + hh, hh / 2.0), BAR_EDGE, 0.9 * opacity, None);
        self.fill(rrect(x0 + 1.0, y0 + 1.0, x0 + w - 1.0, y0 + hh - 1.0, hh / 2.0 - 1.0), BAR_BG, 0.9 * opacity, None);
        let track = px(64.0).min(w * 0.35);
        let mut t = self.text(label, 12.0 * dpi, 15.0 * dpi, None);
        let tx = x0 + px(12.0);
        let ty = y0 + (hh - t.h) / 2.0;
        self.draw_text(&mut t, tx, ty, BAR_INK, opacity, Some([x0, y0, x0 + w - track - px(20.0), y0 + hh]));
        let (tx0, ty0, th) = (x0 + w - track - px(12.0), y0 + hh / 2.0 - px(2.0), px(4.0).max(3.0));
        self.fill(rrect(tx0, ty0, tx0 + track, ty0 + th, th / 2.0), BAR_DIV, opacity, None);
        let f = (track * frac.clamp(0.0, 1.0)).round();
        if f > 0.0 { self.fill(rrect(tx0, ty0, tx0 + f, ty0 + th, th / 2.0), BAR_INK, opacity, None); }
    }

    /// A white panel with a dark edge (the chat box and cards).
    pub fn panel(&mut self, r: [f32; 4], dpi: f32) {
        self.fill(rrect(r[0], r[1] + 2.0 * dpi, r[2], r[3] + 2.0 * dpi, 8.0 * dpi), 0x151326, 0.5, None);
        self.fill(rrect(r[0], r[1], r[2], r[3], 8.0 * dpi), 0x171722, 1.0, None);
        self.fill(rrect(r[0] + dpi, r[1] + dpi, r[2] - dpi, r[3] - dpi, 7.0 * dpi), WHITE, 1.0, None);
    }

    /// A text field: its text (or the placeholder, faint) and a caret at the end when focused.
    pub fn field(&mut self, r: [f32; 4], dpi: f32, text: &str, placeholder: &str, caret: bool) {
        self.fill(rrect(r[0], r[1], r[2], r[3], 4.0 * dpi), 0x8a8494, 1.0, None);
        self.fill(rrect(r[0] + dpi, r[1] + dpi, r[2] - dpi, r[3] - dpi, 3.0 * dpi), WHITE, 1.0, None);
        let size = 14.0 * dpi;
        let shown = if text.is_empty() { placeholder } else { text };
        let mut t = self.text(shown, size, size * 1.3, None);
        let pad = 6.0 * dpi;
        let room = r[2] - r[0] - 2.0 * pad;
        let end = if text.is_empty() { 0.0 } else { Ui::text_end(&t) };
        let shift = (end - room).max(0.0);   // long lines scroll left so the end stays in view
        let (tx, ty) = (r[0] + pad - shift, r[1] + (r[3] - r[1] - t.h) / 2.0);
        self.draw_text(&mut t, tx, ty, if text.is_empty() { 0x9a94a4 } else { INK }, 1.0, Some([r[0] + dpi, r[1], r[2] - dpi, r[3]]));
        if caret { let cx = (tx + end).min(r[2] - pad); self.fill(Rect::from_xywh(cx, ty + 2.0 * dpi, dpi.max(1.0), t.h.max(size) - 4.0 * dpi).map(PathBuilder::from_rect), INK, 1.0, None); }
    }

    /// A button (chip style); `default` gets the red rule (Enter picks it).
    pub fn button(&mut self, r: [f32; 4], dpi: f32, label: &str, default: bool, hot: bool) {
        self.fill(rrect(r[0], r[1], r[2], r[3], 5.0 * dpi), 0x171722, 1.0, None);
        self.fill(rrect(r[0] + dpi, r[1] + dpi, r[2] - dpi, r[3] - dpi, 4.0 * dpi), if hot { 0xf1eef4 } else { WHITE }, 1.0, None);
        if default { self.fill(Rect::from_ltrb(r[0] + 4.0 * dpi, r[3] - 3.0 * dpi, r[2] - 4.0 * dpi, r[3] - dpi).map(PathBuilder::from_rect), 0xb5163a, 1.0, None); }
        let size = 13.0 * dpi;
        let mut t = self.text(label, size, size * 1.3, None);
        let (tx, ty) = (r[0] + ((r[2] - r[0]) - t.w).max(0.0) / 2.0, r[1] + (r[3] - r[1] - t.h) / 2.0);
        self.draw_text(&mut t, tx, ty, INK, 1.0, Some(r));
    }

    /// A line of (wrapped) text; returns its height.
    pub fn label(&mut self, s: &str, x: f32, y: f32, w: f32, size: f32, color: u32) -> f32 {
        let mut t = self.text(s, size, size * 1.3, Some(w));
        self.draw_text(&mut t, x, y, color, 1.0, None);
        t.h
    }

    pub fn premultiplied(&self) -> &[u8] { self.pix.data() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bubble_lays_out_and_draws() {
        let mut ui = super::Ui::new();
        ui.begin(300, 500);
        let chips = ["Yes", "No", "Maybe later"];
        let hit = ui.bubble(&super::Bubble { text: "Hello there, this is a long line that should wrap inside the bubble.", bottom: 200.0, opacity: 1.0, dpi: 1.0, chips: &chips, action: true, scroll: 0.0 });
        assert!(hit.rect[0] >= 0.0 && hit.rect[2] <= 300.0 && hit.rect[3] <= 201.0 && hit.rect[1] < hit.rect[3], "{:?}", hit.rect);
        assert_eq!(hit.chips.len(), 3);
        let painted = ui.premultiplied().chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(painted > 1000, "bubble pixels drawn: {painted}");
        let (bar, buttons) = ui.bar(150.0, 260.0, 1.0, Some(0));
        assert_eq!(buttons.len(), 5);
        assert!(buttons.iter().all(|b| b[0] >= bar[0] && b[2] <= bar[2]));
    }
}
