//! PowerPoint files (.pptx) to PDF: one page per slide, at the slide's own size.
//!
//! Drawn: the background colour (or picture), shapes from the slide master and layout, text
//! boxes and placeholders (size, bold, italic, underline, colour, alignment, bullets and
//! numbers, with the master's text styles), rectangles, rounded rectangles, ellipses, lines,
//! a few other simple shapes and freeforms, pictures (cropped as on the slide), groups and
//! simple tables. Placeholders without their own position take it from the layout or master.
//! Left out: charts, SmartArt, effects such as shadows, rotation, and hidden slides.

// The coordinator wires these into the actions list; until then only the tests reach them.
#![cfg_attr(not(test), allow(dead_code))]

use super::naming;
use super::office::{
    Align, LineRule, Node, Package, Pictures, Rels, Span, draw_line, ellipse_path, emu, face_of, font_book, hex, pages_note, polygon, rect_path, round_rect_path, wrap, Line,
};
use super::paper::{Paper, Rgb, Seg};
use super::{Ctx, Outcome, Res, fail, pdf};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

// ---------- Colours ----------

#[derive(Default, Clone)]
struct Theme {
    colors: HashMap<String, Rgb>,
    major: Option<String>,
    minor: Option<String>,
    /// Line widths of the theme's line styles, in points.
    lines: Vec<f32>,
}

fn read_theme(root: &Node) -> Theme {
    let mut t = Theme::default();
    if let Some(cs) = root.find("clrScheme") {
        for c in cs.elems() {
            let col = c.child("srgbClr").and_then(|s| s.attr("val")).and_then(hex).or_else(|| c.child("sysClr").and_then(|s| s.attr("lastClr")).and_then(hex));
            if let Some(col) = col {
                t.colors.insert(c.name.clone(), col);
            }
        }
    }
    if let Some(fs) = root.find("fontScheme") {
        t.major = fs.at(&["majorFont", "latin"]).and_then(|l| l.attr("typeface")).filter(|s| !s.is_empty()).map(str::to_string);
        t.minor = fs.at(&["minorFont", "latin"]).and_then(|l| l.attr("typeface")).filter(|s| !s.is_empty()).map(str::to_string);
    }
    if let Some(ls) = root.find("lnStyleLst") {
        t.lines = ls.children("ln").map(|l| emu(l.attr_f("w").unwrap_or(9525.0))).collect();
    }
    t
}

/// The theme and how the master maps names such as "bg1" and "tx1" onto it.
#[derive(Clone, Default)]
struct Colors {
    theme: Theme,
    map: HashMap<String, String>,
}

impl Colors {
    fn scheme(&self, name: &str) -> Option<Rgb> {
        let real = self.map.get(name).map(String::as_str).unwrap_or(match name {
            "bg1" => "lt1",
            "tx1" => "dk1",
            "bg2" => "lt2",
            "tx2" => "dk2",
            n => n,
        });
        self.theme.colors.get(real).copied()
    }

    /// A colour element such as `<a:srgbClr val="FF0000"><a:lumMod val="75000"/></a:srgbClr>`.
    fn color(&self, el: &Node, ph: Option<Rgb>) -> Option<Rgb> {
        let base = match el.name.as_str() {
            "srgbClr" => el.attr("val").and_then(hex),
            "schemeClr" => {
                let v = el.attr("val").unwrap_or("");
                if v == "phClr" { ph.or_else(|| self.scheme("tx1")) } else { self.scheme(v) }
            }
            "sysClr" => el.attr("lastClr").and_then(hex).or_else(|| match el.attr("val") {
                Some("window") => Some([1.0; 3]),
                _ => Some([0.0; 3]),
            }),
            "prstClr" => preset(el.attr("val").unwrap_or("")),
            "scrgbClr" => {
                let g = |k: &str| (el.attr_f(k).unwrap_or(0.0) / 100000.0).clamp(0.0, 1.0);
                Some([g("r"), g("g"), g("b")])
            }
            "hslClr" => {
                let h = el.attr_f("hue").unwrap_or(0.0) / 60000.0 / 360.0;
                let s = el.attr_f("sat").unwrap_or(0.0) / 100000.0;
                let l = el.attr_f("lum").unwrap_or(0.0) / 100000.0;
                Some(from_hsl(h, s, l))
            }
            _ => None,
        }?;
        Some(modify(base, el))
    }

    /// The colour inside an element such as `solidFill` or `fontRef`.
    fn color_in(&self, parent: &Node, ph: Option<Rgb>) -> Option<Rgb> {
        parent.elems().find_map(|c| self.color(c, ph))
    }

    /// What a shape is filled with: `Some(None)` for no fill, `None` when it does not say.
    fn fill(&self, parent: &Node, ph: Option<Rgb>) -> Option<Fill> {
        for c in parent.elems() {
            match c.name.as_str() {
                "noFill" => return Some(Fill::None),
                "solidFill" => return Some(self.color_in(c, ph).map(Fill::Solid).unwrap_or(Fill::None)),
                "gradFill" => {
                    // The colour halfway along stands in for the gradient.
                    let stops: Vec<Rgb> = c.child("gsLst").map(|l| l.children("gs").filter_map(|g| self.color_in(g, ph)).collect()).unwrap_or_default();
                    return Some(match stops.len() {
                        0 => Fill::None,
                        n => {
                            let (a, b) = (stops[0], stops[n - 1]);
                            Fill::Solid([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0])
                        }
                    });
                }
                "pattFill" => return Some(c.child("fgClr").and_then(|f| self.color_in(f, ph)).map(Fill::Solid).unwrap_or(Fill::None)),
                "blipFill" => return Some(c.find("blip").and_then(|b| b.attr("embed")).map(|r| Fill::Picture(r.to_string(), src_rect(c))).unwrap_or(Fill::None)),
                "grpFill" => return Some(Fill::None),
                _ => {}
            }
        }
        None
    }
}

#[derive(Clone, Debug)]
enum Fill {
    None,
    Solid(Rgb),
    /// A picture by relationship id, and how much is cut from each side.
    Picture(String, [f32; 4]),
}

fn src_rect(blip_fill: &Node) -> [f32; 4] {
    let Some(r) = blip_fill.child("srcRect") else { return [0.0; 4] };
    let g = |k: &str| r.attr_f(k).unwrap_or(0.0) / 100000.0;
    [g("l"), g("t"), g("r"), g("b")]
}

fn preset(name: &str) -> Option<Rgb> {
    Some(match name {
        "black" => [0.0, 0.0, 0.0],
        "white" => [1.0, 1.0, 1.0],
        "red" => [1.0, 0.0, 0.0],
        "green" => [0.0, 0.5, 0.0],
        "lime" => [0.0, 1.0, 0.0],
        "blue" => [0.0, 0.0, 1.0],
        "yellow" => [1.0, 1.0, 0.0],
        "orange" => [1.0, 0.65, 0.0],
        "gray" | "grey" => [0.5, 0.5, 0.5],
        "silver" => [0.75, 0.75, 0.75],
        "navy" => [0.0, 0.0, 0.5],
        "purple" => [0.5, 0.0, 0.5],
        _ => return None,
    })
}

fn to_hsl(c: Rgb) -> (f32, f32, f32) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == c[0] {
        (c[1] - c[2]) / d + if c[1] < c[2] { 6.0 } else { 0.0 }
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    if s <= 0.0 {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

/// Lighter, darker and the like, in the order they are written.
fn modify(mut c: Rgb, el: &Node) -> Rgb {
    for m in el.elems() {
        let v = m.attr_f("val").unwrap_or(100000.0) / 100000.0;
        match m.name.as_str() {
            "lumMod" | "lumOff" | "satMod" => {
                let (h, s, l) = to_hsl(c);
                c = match m.name.as_str() {
                    "lumMod" => from_hsl(h, s, (l * v).clamp(0.0, 1.0)),
                    "lumOff" => from_hsl(h, s, (l + v).clamp(0.0, 1.0)),
                    _ => from_hsl(h, (s * v).clamp(0.0, 1.0), l),
                };
            }
            "tint" => c = c.map(|x| x + (1.0 - x) * (1.0 - v)),
            "shade" => c = c.map(|x| x * v),
            _ => {}
        }
    }
    c.map(|x| x.clamp(0.0, 1.0))
}

// ---------- Text styles ----------

#[derive(Clone, Debug)]
enum Bullet {
    None,
    Char(String),
    /// Numbered: the kind such as "arabicPeriod", and where it starts.
    Auto(String, i64),
}

#[derive(Clone, Copy, Debug)]
enum Spc {
    Pts(f32),
    /// A share of the letter size.
    Pct(f32),
}

#[derive(Clone, Default, Debug)]
struct Lvl {
    align: Option<Align>,
    mar_l: Option<f32>,
    indent: Option<f32>,
    bullet: Option<Bullet>,
    bu_color: Option<Rgb>,
    bu_size: Option<f32>,
    size: Option<f32>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    color: Option<Rgb>,
    font: Option<String>,
    line: Option<LineRule>,
    before: Option<Spc>,
    after: Option<Spc>,
    caps: Option<bool>,
}

impl Lvl {
    fn over(&mut self, o: &Lvl) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(align, mar_l, indent, bullet, bu_color, bu_size, size, bold, italic, underline, strike, color, font, line, before, after, caps);
    }
}

type Lst = Vec<Lvl>;

fn spc(n: &Node) -> Option<Spc> {
    if let Some(p) = n.child("spcPts") {
        return p.attr_f("val").map(|v| Spc::Pts(v / 100.0));
    }
    n.child("spcPct").and_then(|p| p.attr_f("val")).map(|v| Spc::Pct(v / 100000.0))
}

fn run_props(l: &mut Lvl, r: &Node, cs: &Colors) {
    if let Some(v) = r.attr_f("sz") {
        l.size = Some(v / 100.0);
    }
    if let Some(b) = r.attr("b") {
        l.bold = Some(b == "1" || b == "true");
    }
    if let Some(i) = r.attr("i") {
        l.italic = Some(i == "1" || i == "true");
    }
    if let Some(u) = r.attr("u") {
        l.underline = Some(u != "none");
    }
    if let Some(s) = r.attr("strike") {
        l.strike = Some(s != "noStrike");
    }
    if let Some(c) = r.attr("cap") {
        l.caps = Some(c == "all");
    }
    if let Some(f) = r.child("solidFill") {
        if let Some(c) = cs.color_in(f, None) {
            l.color = Some(c);
        }
    }
    if let Some(f) = r.child("latin").and_then(|f| f.attr("typeface")) {
        l.font = Some(f.to_string());
    }
}

fn para_props(n: &Node, cs: &Colors) -> Lvl {
    let mut l = Lvl::default();
    if let Some(a) = n.attr("algn") {
        l.align = Some(match a {
            "ctr" => Align::Center,
            "r" => Align::Right,
            "just" | "dist" | "justLow" | "thaiDist" => Align::Justify,
            _ => Align::Left,
        });
    }
    l.mar_l = n.attr_f("marL").map(emu);
    l.indent = n.attr_f("indent").map(emu);
    for c in n.elems() {
        match c.name.as_str() {
            "buNone" => l.bullet = Some(Bullet::None),
            "buChar" => l.bullet = Some(Bullet::Char(c.attr("char").unwrap_or("\u{2022}").to_string())),
            "buAutoNum" => l.bullet = Some(Bullet::Auto(c.attr("type").unwrap_or("arabicPeriod").to_string(), c.attr("startAt").and_then(|v| v.parse().ok()).unwrap_or(1))),
            "buClr" => l.bu_color = cs.color_in(c, None),
            "buSzPct" => l.bu_size = c.attr_f("val").map(|v| v / 100000.0),
            "lnSpc" => {
                l.line = spc(c).map(|s| match s {
                    Spc::Pct(p) => LineRule::Auto(p.clamp(0.3, 5.0)),
                    Spc::Pts(p) => LineRule::Exact(p.max(1.0)),
                })
            }
            "spcBef" => l.before = spc(c),
            "spcAft" => l.after = spc(c),
            "defRPr" => run_props(&mut l, c, cs),
            _ => {}
        }
    }
    l
}

fn list_style(n: Option<&Node>, cs: &Colors) -> Lst {
    let mut out = vec![Lvl::default(); 9];
    let Some(n) = n else { return out };
    if let Some(d) = n.child("defPPr") {
        let base = para_props(d, cs);
        for l in &mut out {
            l.over(&base);
        }
    }
    for (i, l) in out.iter_mut().enumerate() {
        if let Some(p) = n.child(&format!("lvl{}pPr", i + 1)) {
            l.over(&para_props(p, cs));
        }
    }
    out
}

fn merge_lst(base: &mut Lst, over: &Lst) {
    for (b, o) in base.iter_mut().zip(over) {
        b.over(o);
    }
}

/// How a text box is set up: insets, anchor, wrapping, shrinking.
#[derive(Clone, Debug)]
struct BodyPr {
    insets: [f32; 4],
    anchor: u8,
    wrap: bool,
    scale: f32,
    line_cut: f32,
    autofit: bool,
}

impl Default for BodyPr {
    fn default() -> Self {
        BodyPr { insets: [7.2, 3.6, 7.2, 3.6], anchor: 0, wrap: true, scale: 1.0, line_cut: 0.0, autofit: false }
    }
}

fn body_over(b: &mut BodyPr, n: &Node) {
    for (i, k) in ["lIns", "tIns", "rIns", "bIns"].iter().enumerate() {
        if let Some(v) = n.attr_f(k) {
            b.insets[i] = emu(v);
        }
    }
    if let Some(a) = n.attr("anchor") {
        b.anchor = match a {
            "ctr" => 1,
            "b" => 2,
            _ => 0,
        };
    }
    if let Some(w) = n.attr("wrap") {
        b.wrap = w != "none";
    }
    if let Some(f) = n.child("normAutofit") {
        b.autofit = true;
        b.scale = f.attr_f("fontScale").map(|v| v / 100000.0).unwrap_or(1.0).clamp(0.1, 1.0);
        b.line_cut = f.attr_f("lnSpcReduction").map(|v| v / 100000.0).unwrap_or(0.0).clamp(0.0, 0.9);
    }
    if n.child("noAutofit").is_some() || n.child("spAutoFit").is_some() {
        b.autofit = false;
        b.scale = 1.0;
        b.line_cut = 0.0;
    }
}

// ---------- Parts ----------

struct Part {
    xml: Node,
    rels: Rels,
}

struct Master {
    part: Rc<Part>,
    colors: Colors,
    title: Lst,
    body: Lst,
    other: Lst,
}

struct Deck {
    pkg: Package,
    pics: Pictures,
    parts: HashMap<String, Rc<Part>>,
    masters: HashMap<String, Rc<Master>>,
    default_text: Lst,
}

impl Deck {
    fn part(&mut self, path: &str) -> Option<Rc<Part>> {
        if let Some(p) = self.parts.get(path) {
            return Some(p.clone());
        }
        let xml = self.pkg.xml(path)?;
        let rels = self.pkg.rels(path);
        let p = Rc::new(Part { xml, rels });
        self.parts.insert(path.to_string(), p.clone());
        Some(p)
    }

    fn master(&mut self, path: &str) -> Option<Rc<Master>> {
        if let Some(m) = self.masters.get(path) {
            return Some(m.clone());
        }
        let part = self.part(path)?;
        let theme = part.rels.of_kind("theme").map(str::to_string).and_then(|t| self.pkg.xml(&t)).map(|t| read_theme(&t)).unwrap_or_default();
        let mut map = HashMap::new();
        if let Some(cm) = part.xml.child("clrMap") {
            for (k, v) in &cm.attrs {
                map.insert(k.clone(), v.clone());
            }
        }
        let colors = Colors { theme, map };
        let styles = part.xml.child("txStyles");
        let title = list_style(styles.and_then(|s| s.child("titleStyle")), &colors);
        let body = list_style(styles.and_then(|s| s.child("bodyStyle")), &colors);
        let other = list_style(styles.and_then(|s| s.child("otherStyle")), &colors);
        let m = Rc::new(Master { part, colors, title, body, other });
        self.masters.insert(path.to_string(), m.clone());
        Some(m)
    }
}

/// The kind of a placeholder as far as matching and text styles go.
fn ph_class(t: Option<&str>) -> &'static str {
    match t {
        Some("title" | "ctrTitle") => "title",
        Some("dt") => "dt",
        Some("ftr") => "ftr",
        Some("sldNum") => "sldNum",
        _ => "body",
    }
}

fn ph_of(shape: &Node) -> Option<&Node> {
    shape.elems().find(|c| c.name.starts_with("nv")).and_then(|nv| nv.child("nvPr")).and_then(|p| p.child("ph"))
}

/// The shape in a layout or master that a placeholder on a slide stands for.
fn find_ph<'a>(tree: &'a Node, ph: &Node, by_idx: bool) -> Option<&'a Node> {
    let idx = ph.attr("idx");
    let class = ph_class(ph.attr("type"));
    let mut by_type = None;
    let mut stack: Vec<&Node> = vec![tree];
    while let Some(n) = stack.pop() {
        for c in n.elems() {
            if c.name == "grpSp" {
                stack.push(c);
                continue;
            }
            let Some(p) = ph_of(c) else { continue };
            if by_idx && idx.is_some() && p.attr("idx") == idx {
                return Some(c);
            }
            if by_type.is_none() && ph_class(p.attr("type")) == class && (class != "body" || ph.attr("type") == p.attr("type") || p.attr("type").is_none() || !by_idx) {
                by_type = Some(c);
            }
        }
    }
    by_type
}

/// Position from `<a:xfrm>` or `<p:xfrm>`: x, y, width, height in EMU, and flips.
fn xfrm_of(x: &Node) -> Option<([f32; 4], bool, bool)> {
    let off = x.child("off")?;
    let ext = x.child("ext")?;
    Some((
        [off.attr_f("x").unwrap_or(0.0), off.attr_f("y").unwrap_or(0.0), ext.attr_f("cx").unwrap_or(0.0), ext.attr_f("cy").unwrap_or(0.0)],
        x.attr("flipH") == Some("1"),
        x.attr("flipV") == Some("1"),
    ))
}

/// From EMU in a group to points on the page.
#[derive(Clone, Copy)]
struct Tf {
    sx: f32,
    sy: f32,
    dx: f32,
    dy: f32,
}

impl Tf {
    fn page() -> Self {
        Tf { sx: 1.0 / 12700.0, sy: 1.0 / 12700.0, dx: 0.0, dy: 0.0 }
    }
    fn rect(&self, r: [f32; 4]) -> [f32; 4] {
        [r[0] * self.sx + self.dx, r[1] * self.sy + self.dy, r[2] * self.sx, r[3] * self.sy]
    }
    fn group(&self, xfrm: &Node) -> Tf {
        let Some((r, _, _)) = xfrm_of(xfrm) else { return *self };
        let ch_off = xfrm.child("chOff");
        let ch_ext = xfrm.child("chExt");
        let (cx, cy) = (ch_off.and_then(|c| c.attr_f("x")).unwrap_or(r[0]), ch_off.and_then(|c| c.attr_f("y")).unwrap_or(r[1]));
        let (cw, ch) = (ch_ext.and_then(|c| c.attr_f("cx")).unwrap_or(r[2]), ch_ext.and_then(|c| c.attr_f("cy")).unwrap_or(r[3]));
        let kx = if cw > 0.0 { r[2] / cw } else { 1.0 };
        let ky = if ch > 0.0 { r[3] / ch } else { 1.0 };
        Tf { sx: self.sx * kx, sy: self.sy * ky, dx: self.dx + self.sx * (r[0] - cx * kx), dy: self.dy + self.sy * (r[1] - cy * ky) }
    }
}

// ---------- Drawing a slide ----------

/// Where a shape is being drawn from: the slide, its layout or its master.
#[derive(Clone, Copy, PartialEq)]
enum Level {
    Master,
    Layout,
    Slide,
}

#[derive(Clone, Copy)]
struct SlideCtx<'a> {
    master: &'a Master,
    layout: Option<&'a Part>,
    /// The part whose relationships pictures are looked up in.
    rels: &'a Rels,
    level: Level,
    slide_no: usize,
}

struct Drawer<'d> {
    paper: Paper,
    deck: &'d mut Deck,
}

impl Drawer<'_> {
    fn picture(&mut self, rels: &Rels, rid: &str, crop: [f32; 4]) -> Option<usize> {
        let target = rels.target(rid)?.to_string();
        if rels.map.get(rid).map(|r| r.external).unwrap_or(true) {
            return None;
        }
        let deck = &mut *self.deck;
        let id = deck.pics.load(&mut deck.pkg, &target)?;
        if crop.iter().any(|v| v.abs() > 0.001) { deck.pics.cropped(id, crop[0], crop[1], crop[2], crop[3]) } else { Some(id) }
    }

    fn background(&mut self, sc: &SlideCtx, slide: &Node) {
        let cs = &sc.master.colors;
        let layout = sc.layout.map(|l| &l.xml);
        let holders: Vec<(&Node, &Rels)> = [Some((slide, sc.rels)), layout.zip(sc.layout.map(|l| &l.rels)), Some((&sc.master.part.xml, &sc.master.part.rels))].into_iter().flatten().collect();
        let (w, h) = (self.paper.width, self.paper.height);
        for (holder, rels) in holders {
            let Some(bg) = holder.at(&["cSld", "bg"]) else { continue };
            if let Some(pr) = bg.child("bgPr") {
                match cs.fill(pr, None) {
                    Some(Fill::Solid(c)) => self.paper.rect(0.0, 0.0, w, h, c),
                    Some(Fill::Picture(rid, crop)) => {
                        if let Some(id) = self.picture(rels, &rid, crop) {
                            self.deck.pics.draw(&mut self.paper, id, 0.0, 0.0, w, h);
                        }
                    }
                    _ => {}
                }
                return;
            }
            if let Some(r) = bg.child("bgRef") {
                if let Some(c) = cs.color_in(r, None) {
                    self.paper.rect(0.0, 0.0, w, h, c);
                }
                return;
            }
        }
    }

    fn tree(&mut self, sc: &SlideCtx, tree: &Node, tf: Tf) {
        for shape in tree.elems() {
            match shape.name.as_str() {
                "sp" | "cxnSp" => self.shape(sc, shape, tf),
                "pic" => self.pic(sc, shape, tf),
                "grpSp" => {
                    let inner = shape.at(&["grpSpPr", "xfrm"]).map(|x| tf.group(x)).unwrap_or(tf);
                    self.tree(sc, shape, inner);
                }
                "graphicFrame" => self.frame(sc, shape, tf),
                "AlternateContent" => {
                    if let Some(c) = shape.child("Choice").or(shape.child("Fallback")) {
                        self.tree(sc, c, tf);
                    }
                }
                _ => {}
            }
        }
    }

    /// The layout and master shapes a placeholder takes after.
    fn inherited<'a>(&self, sc: &'a SlideCtx, shape: &Node) -> (Option<&'a Node>, Option<&'a Node>) {
        let Some(ph) = ph_of(shape) else { return (None, None) };
        let master_tree = sc.master.part.xml.at(&["cSld", "spTree"]);
        match sc.level {
            Level::Slide => {
                let lay = sc.layout.and_then(|l| l.xml.at(&["cSld", "spTree"])).and_then(|t| find_ph(t, ph, true));
                let mas = master_tree.and_then(|t| find_ph(t, lay.and_then(ph_of).unwrap_or(ph), false));
                (lay, mas)
            }
            Level::Layout => (None, master_tree.and_then(|t| find_ph(t, ph, false))),
            Level::Master => (None, None),
        }
    }

    fn hidden(shape: &Node) -> bool {
        shape.elems().find(|c| c.name.starts_with("nv")).and_then(|nv| nv.elems().find(|c| c.name == "cNvPr")).and_then(|c| c.attr("hidden")).map(|h| h == "1" || h == "true").unwrap_or(false)
    }

    fn box_of(&self, shape: &Node, chain: &[Option<&Node>], tf: Tf) -> Option<([f32; 4], bool, bool)> {
        let own = shape.child("spPr").and_then(|s| s.child("xfrm")).and_then(xfrm_of);
        let found = own.or_else(|| chain.iter().flatten().find_map(|n| n.child("spPr").and_then(|s| s.child("xfrm")).and_then(xfrm_of)))?;
        // Placeholders that take their place from the layout are already on the page.
        let tf = if own.is_some() { tf } else { Tf::page() };
        Some((tf.rect(found.0), found.1, found.2))
    }

    fn shape(&mut self, sc: &SlideCtx, shape: &Node, tf: Tf) {
        if Self::hidden(shape) {
            return;
        }
        // Placeholders on layouts and masters are only prompts.
        if sc.level != Level::Slide && ph_of(shape).is_some() {
            return;
        }
        let (lay, mas) = self.inherited(sc, shape);
        let Some((r, flip_h, flip_v)) = self.box_of(shape, &[lay, mas], tf) else { return };
        let [x, y, w, h] = r;
        let cs = &sc.master.colors;
        let sp_pr = shape.child("spPr");
        let style = shape.child("style");
        let geom = sp_pr.and_then(|s| s.child("prstGeom")).and_then(|g| g.attr("prst")).unwrap_or(if shape.name == "cxnSp" { "line" } else { "rect" });
        let cust = sp_pr.and_then(|s| s.child("custGeom"));

        // Fill: the shape's own, else the shape style's.
        let mut fill = sp_pr.and_then(|s| cs.fill(s, None));
        if fill.is_none() {
            if let Some(fr) = style.and_then(|s| s.child("fillRef")) {
                if fr.attr_f("idx").unwrap_or(0.0) > 0.0 {
                    fill = cs.color_in(fr, None).map(Fill::Solid);
                }
            }
        }
        // Outline.
        let mut stroke: Option<(Rgb, f32)> = None;
        let ln = sp_pr.and_then(|s| s.child("ln"));
        let ln_fill = ln.and_then(|l| cs.fill(l, None));
        let ln_w = ln.and_then(|l| l.attr_f("w")).map(emu);
        match ln_fill {
            Some(Fill::Solid(c)) => stroke = Some((c, ln_w.unwrap_or(0.75))),
            Some(_) => {}
            None => {
                if let Some(lr) = style.and_then(|s| s.child("lnRef")) {
                    let idx = lr.attr_f("idx").unwrap_or(0.0) as usize;
                    if idx > 0 {
                        if let Some(c) = cs.color_in(lr, None) {
                            let w = ln_w.or_else(|| cs.theme.lines.get(idx - 1).copied()).unwrap_or(0.75);
                            stroke = Some((c, w));
                        }
                    }
                }
            }
        }
        let stroke = stroke.map(|(c, w)| (c, w.max(0.25)));
        let solid = match &fill {
            Some(Fill::Solid(c)) => Some(*c),
            _ => None,
        };
        let is_line = matches!(geom, "line" | "straightConnector1" | "lineInv") || geom.starts_with("bentConnector") || geom.starts_with("curvedConnector");
        if is_line && cust.is_none() {
            if let Some((c, lw)) = stroke {
                let (x1, x2) = if flip_h { (x + w, x) } else { (x, x + w) };
                let (y1, y2) = if flip_v { (y + h, y) } else { (y, y + h) };
                let (y1, y2) = if geom == "lineInv" { (y2, y1) } else { (y1, y2) };
                self.paper.line(x1, y1, x2, y2, lw, c);
            }
        } else {
            let path = match cust {
                Some(c) => custom_path(c, x, y, w, h),
                None => preset_path(geom, x, y, w, h, sp_pr.and_then(|s| s.find("gd")).and_then(|g| g.attr("fmla")).and_then(|f| f.strip_prefix("val ")).and_then(|v| v.trim().parse::<f32>().ok())),
            };
            if let Some(Fill::Picture(rid, crop)) = &fill {
                if let Some(id) = self.picture(sc.rels, rid, *crop) {
                    self.deck.pics.draw(&mut self.paper, id, x, y, w, h);
                }
            }
            self.paper.path(&path, solid, stroke);
        }
        // Words.
        if let Some(tx) = shape.child("txBody") {
            let font_color = style.and_then(|s| s.child("fontRef")).and_then(|f| cs.color_in(f, None));
            self.text_body(sc, shape, tx, [x, y, w, h], &[lay, mas], font_color);
        }
    }

    fn pic(&mut self, sc: &SlideCtx, shape: &Node, tf: Tf) {
        if Self::hidden(shape) {
            return;
        }
        let (lay, mas) = self.inherited(sc, shape);
        let Some((r, _, _)) = self.box_of(shape, &[lay, mas], tf) else { return };
        let Some(bf) = shape.child("blipFill") else { return };
        let Some(rid) = bf.find("blip").and_then(|b| b.attr("embed")) else { return };
        if let Some(id) = self.picture(sc.rels, rid, src_rect(bf)) {
            self.deck.pics.draw(&mut self.paper, id, r[0], r[1], r[2], r[3]);
        }
        let cs = &sc.master.colors;
        if let Some(ln) = shape.child("spPr").and_then(|s| s.child("ln")) {
            if let Some(Fill::Solid(c)) = cs.fill(ln, None) {
                let lw = ln.attr_f("w").map(emu).unwrap_or(0.75);
                self.paper.path(&rect_path(r[0], r[1], r[2], r[3]), None, Some((c, lw)));
            }
        }
    }

    /// The text styles for a text body, from the master down to the shape.
    fn levels(&self, sc: &SlideCtx, shape: &Node, chain: &[Option<&Node>]) -> (Lst, BodyPr) {
        let cs = &sc.master.colors;
        let ph = ph_of(shape).or_else(|| chain.iter().flatten().find_map(|n| ph_of(n)));
        let mut lst = self.deck.default_text.clone();
        let mut body = BodyPr::default();
        match ph.map(|p| ph_class(p.attr("type"))) {
            Some("title") => merge_lst(&mut lst, &sc.master.title),
            Some("body") => merge_lst(&mut lst, &sc.master.body),
            Some(_) => merge_lst(&mut lst, &sc.master.other),
            None => merge_lst(&mut lst, &sc.master.other),
        }
        for n in chain.iter().rev().flatten() {
            if let Some(tx) = n.child("txBody") {
                merge_lst(&mut lst, &list_style(tx.child("lstStyle"), cs));
                if let Some(b) = tx.child("bodyPr") {
                    body_over(&mut body, b);
                }
            }
        }
        if let Some(tx) = shape.child("txBody") {
            merge_lst(&mut lst, &list_style(tx.child("lstStyle"), cs));
            if let Some(b) = tx.child("bodyPr") {
                body_over(&mut body, b);
            }
        }
        (lst, body)
    }

    fn text_body(&mut self, sc: &SlideCtx, shape: &Node, tx: &Node, r: [f32; 4], chain: &[Option<&Node>], font_color: Option<Rgb>) {
        let (lst, body) = self.levels(sc, shape, chain);
        let default_color = font_color.or_else(|| sc.master.colors.scheme("tx1")).unwrap_or([0.0; 3]);
        let paras = paragraphs(tx, &lst, &sc.master.colors, default_color, sc.slide_no);
        if paras.iter().all(|p| p.spans.iter().all(|s| s.text.trim().is_empty())) {
            return;
        }
        let [x, y, w, h] = r;
        let inner_w = (w - body.insets[0] - body.insets[2]).max(8.0);
        let inner_h = h - body.insets[1] - body.insets[3];
        let mut scale = body.scale;
        let mut cut = body.line_cut;
        let mut laid = lay_paras(&mut self.paper, &paras, inner_w, body.wrap, scale, cut);
        // Text that does not fit a box set to shrink is made smaller, as PowerPoint does.
        if body.autofit {
            let mut tries = 0;
            while laid.1 > inner_h && scale > 0.4 && tries < 12 {
                scale *= 0.92;
                cut = (cut + 0.02).min(0.2);
                laid = lay_paras(&mut self.paper, &paras, inner_w, body.wrap, scale, cut);
                tries += 1;
            }
        }
        let (boxes, total) = laid;
        let mut cy = match body.anchor {
            1 => y + body.insets[1] + (inner_h - total) / 2.0,
            2 => y + h - body.insets[3] - total,
            _ => y + body.insets[1],
        };
        let left = x + body.insets[0];
        let mut pics = std::mem::take(&mut self.deck.pics);
        for b in &boxes {
            cy += b.before;
            for (i, line) in b.lines.iter().enumerate() {
                let lh = line.height(b.rule);
                let base = cy + line.baseline(b.rule);
                let (lx, lw) = if i == 0 { (left + b.first_x, inner_w - b.first_x) } else { (left + b.left, inner_w - b.left) };
                if i == 0 {
                    if let Some(m) = &b.marker {
                        self.paper.text(left + b.marker_x, base, &m.text, m.face, m.size, m.color);
                    }
                }
                draw_line(&mut self.paper, &mut pics, &b.spans, line, lx, base, lw, b.align);
                cy += lh;
            }
            cy += b.after;
        }
        self.deck.pics = pics;
    }

    fn frame(&mut self, sc: &SlideCtx, shape: &Node, tf: Tf) {
        let Some(tbl) = shape.find("tbl") else { return };
        let Some((r, _, _)) = shape.child("xfrm").and_then(xfrm_of) else { return };
        let [x, y, _, _] = tf.rect(r);
        let cs = &sc.master.colors;
        let cols: Vec<f32> = tbl.child("tblGrid").map(|g| g.children("gridCol").map(|c| c.attr_f("w").unwrap_or(0.0) * tf.sx).collect()).unwrap_or_default();
        if cols.is_empty() {
            return;
        }
        let tpr = tbl.child("tblPr");
        let first_row = tpr.and_then(|p| p.attr("firstRow")).map(|v| v == "1").unwrap_or(false);
        let band = tpr.and_then(|p| p.attr("bandRow")).map(|v| v == "1").unwrap_or(false);
        let styled = tpr.and_then(|p| p.child("tableStyleId")).is_some() || first_row || band;
        let accent = cs.scheme("accent1").unwrap_or([0.27, 0.45, 0.77]);
        let light = |k: f32| accent.map(|c| c + (1.0 - c) * k);
        let mut lst = self.deck.default_text.clone();
        merge_lst(&mut lst, &sc.master.other);
        let rows: Vec<&Node> = tbl.children("tr").collect();
        let mut starts = vec![0.0f32];
        for c in &cols {
            starts.push(starts.last().unwrap() + c);
        }
        // Lay out every cell first, so rows grow to fit their words.
        struct CellLay {
            col: usize,
            span: usize,
            down: usize,
            fill: Option<Rgb>,
            boxes: Vec<ParaLay>,
            text_h: f32,
            mar: [f32; 4],
            anchor: u8,
            borders: [Option<(Rgb, f32)>; 4],
        }
        let mut heights: Vec<f32> = rows.iter().map(|r| r.attr_f("h").unwrap_or(0.0) * tf.sy).collect();
        let mut grid: Vec<Vec<CellLay>> = Vec::new();
        for (ri, tr) in rows.iter().enumerate() {
            let mut col = 0;
            let mut cells = Vec::new();
            for tc in tr.children("tc") {
                let span = tc.attr("gridSpan").and_then(|v| v.parse().ok()).unwrap_or(1usize).max(1);
                let down = tc.attr("rowSpan").and_then(|v| v.parse().ok()).unwrap_or(1usize).max(1);
                let merged = tc.attr("hMerge") == Some("1") || tc.attr("vMerge") == Some("1");
                let here = col;
                col += 1;
                if merged {
                    continue;
                }
                let tcpr = tc.child("tcPr");
                let header = styled && first_row && ri == 0;
                let mut fill = tcpr.and_then(|p| cs.fill(p, None)).and_then(|f| match f {
                    Fill::Solid(c) => Some(Some(c)),
                    Fill::None => Some(None),
                    _ => None,
                });
                if fill.is_none() && styled {
                    fill = Some(Some(if header {
                        accent
                    } else if band && (ri - first_row as usize) % 2 == 0 {
                        light(0.6)
                    } else {
                        light(0.8)
                    }));
                }
                let mar = [
                    tcpr.and_then(|p| p.attr_f("marL")).map(emu).unwrap_or(7.2),
                    tcpr.and_then(|p| p.attr_f("marT")).map(emu).unwrap_or(3.6),
                    tcpr.and_then(|p| p.attr_f("marR")).map(emu).unwrap_or(7.2),
                    tcpr.and_then(|p| p.attr_f("marB")).map(emu).unwrap_or(3.6),
                ];
                let anchor = match tcpr.and_then(|p| p.attr("anchor")) {
                    Some("ctr") => 1,
                    Some("b") => 2,
                    _ => 0,
                };
                let mut borders = [None; 4];
                for (k, name) in ["lnL", "lnT", "lnR", "lnB"].iter().enumerate() {
                    if let Some(l) = tcpr.and_then(|p| p.child(name)) {
                        if let Some(Fill::Solid(c)) = cs.fill(l, None) {
                            borders[k] = Some((c, l.attr_f("w").map(emu).unwrap_or(0.75)));
                        }
                    } else if styled {
                        borders[k] = Some(([1.0; 3], 1.0));
                    }
                }
                let end = (here + span).min(cols.len());
                let width = starts[end] - starts[here.min(cols.len())];
                let color = if header { [1.0; 3] } else { cs.scheme("tx1").unwrap_or([0.0; 3]) };
                // The table's look sets the words' colour; colours on the words themselves win.
                let mut cell_lst = lst.clone();
                for l in &mut cell_lst {
                    l.color = Some(color);
                    if header {
                        l.bold = Some(true);
                    }
                }
                let paras = tc.child("txBody").map(|t| paragraphs(t, &cell_lst, cs, color, sc.slide_no)).unwrap_or_default();
                let (boxes, text_h) = lay_paras(&mut self.paper, &paras, (width - mar[0] - mar[2]).max(8.0), true, 1.0, 0.0);
                cells.push(CellLay { col: here, span, down, fill: fill.flatten(), boxes, text_h, mar, anchor, borders });
                col = here + span;
            }
            grid.push(cells);
        }
        for (ri, cells) in grid.iter().enumerate() {
            for c in cells.iter().filter(|c| c.down == 1) {
                heights[ri] = heights[ri].max(c.text_h + c.mar[1] + c.mar[3]);
            }
        }
        let mut tops = vec![y];
        for h in &heights {
            tops.push(tops.last().unwrap() + h);
        }
        let mut pics = std::mem::take(&mut self.deck.pics);
        for (ri, cells) in grid.iter().enumerate() {
            for c in cells {
                let end = (c.col + c.span).min(cols.len());
                let cx = x + starts[c.col.min(cols.len())];
                let cw = starts[end] - starts[c.col.min(cols.len())];
                let last = (ri + c.down).min(heights.len());
                let cy = tops[ri];
                let ch = tops[last] - cy;
                if let Some(f) = c.fill {
                    self.paper.rect(cx, cy, cw, ch, f);
                }
                let inner_h = ch - c.mar[1] - c.mar[3];
                let mut ty = match c.anchor {
                    1 => cy + c.mar[1] + (inner_h - c.text_h) / 2.0,
                    2 => cy + ch - c.mar[3] - c.text_h,
                    _ => cy + c.mar[1],
                };
                let inner_w = cw - c.mar[0] - c.mar[2];
                for b in &c.boxes {
                    ty += b.before;
                    for (i, line) in b.lines.iter().enumerate() {
                        let base = ty + line.baseline(b.rule);
                        let (lx, lw) = if i == 0 { (cx + c.mar[0] + b.first_x, inner_w - b.first_x) } else { (cx + c.mar[0] + b.left, inner_w - b.left) };
                        if i == 0 {
                            if let Some(m) = &b.marker {
                                self.paper.text(cx + c.mar[0] + b.marker_x, base, &m.text, m.face, m.size, m.color);
                            }
                        }
                        draw_line(&mut self.paper, &mut pics, &b.spans, line, lx, base, lw, b.align);
                        ty += line.height(b.rule);
                    }
                    ty += b.after;
                }
                let edges = [(cx, cy, cx, cy + ch), (cx, cy, cx + cw, cy), (cx + cw, cy, cx + cw, cy + ch), (cx, cy + ch, cx + cw, cy + ch)];
                for (k, (x1, y1, x2, y2)) in edges.iter().enumerate() {
                    if let Some((col, lw)) = c.borders[k] {
                        self.paper.line(*x1, *y1, *x2, *y2, lw, col);
                    }
                }
            }
        }
        self.deck.pics = pics;
    }
}

/// One paragraph of a text box, ready to lay out.
struct PPara {
    spans: Vec<Span>,
    align: Align,
    mar_l: f32,
    indent: f32,
    marker: Option<Span>,
    line: LineRule,
    before: Spc,
    after: Spc,
    size: f32,
}

fn auto_number(kind: &str, n: i64) -> String {
    let roman = |mut n: i64| {
        let table = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
        let mut s = String::new();
        for (v, r) in table {
            while n >= v {
                s.push_str(r);
                n -= v;
            }
        }
        s
    };
    let letter = |n: i64| ((b'a' + ((n.max(1) - 1) % 26) as u8) as char).to_string();
    let core = if kind.starts_with("alphaLc") {
        letter(n)
    } else if kind.starts_with("alphaUc") {
        letter(n).to_uppercase()
    } else if kind.starts_with("romanLc") {
        roman(n)
    } else if kind.starts_with("romanUc") {
        roman(n).to_uppercase()
    } else {
        n.to_string()
    };
    if kind.ends_with("ParenBoth") {
        format!("({core})")
    } else if kind.ends_with("ParenR") {
        format!("{core})")
    } else if kind.ends_with("Plain") {
        core
    } else {
        format!("{core}.")
    }
}

fn paragraphs(tx: &Node, lst: &Lst, cs: &Colors, default_color: Rgb, slide_no: usize) -> Vec<PPara> {
    let mut out = Vec::new();
    // Numbered lists count on while the level and kind stay the same.
    let mut counters: HashMap<usize, (String, i64)> = HashMap::new();
    for p in tx.children("p") {
        let ppr = p.child("pPr");
        let lvl = ppr.and_then(|n| n.attr("lvl")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(8);
        let mut style = lst[lvl].clone();
        if let Some(pp) = ppr {
            style.over(&para_props(pp, cs));
        }
        let span_of = |text: String, r: Option<&Node>| -> Span {
            let mut l = style.clone();
            if let Some(r) = r {
                run_props(&mut l, r, cs);
            }
            let size = l.size.unwrap_or(18.0);
            let font = match l.font.as_deref() {
                Some("+mj-lt") => cs.theme.major.clone(),
                Some("+mn-lt") => cs.theme.minor.clone(),
                f => f.map(str::to_string),
            };
            let text = if l.caps == Some(true) { text.to_uppercase() } else { text };
            let mut s = Span::text(text, face_of(l.bold.unwrap_or(false), l.italic.unwrap_or(false), font.as_deref()), size, l.color.unwrap_or(default_color));
            s.underline = l.underline.unwrap_or(false);
            s.strike = l.strike.unwrap_or(false);
            if let Some(b) = r.and_then(|r| r.attr("baseline")).and_then(|v| v.parse::<f32>().ok()) {
                if b != 0.0 {
                    s.size = size * 0.65;
                    s.rise = size * b / 100000.0;
                }
            }
            s
        };
        let mut spans = Vec::new();
        let mut first_size: Option<f32> = None;
        for k in p.elems() {
            match k.name.as_str() {
                "r" | "fld" => {
                    let mut text = k.child("t").map(|t| t.text()).unwrap_or_default();
                    if k.name == "fld" && k.attr("type") == Some("slidenum") {
                        text = slide_no.to_string();
                    }
                    if text.is_empty() {
                        continue;
                    }
                    let s = span_of(text, k.child("rPr"));
                    first_size.get_or_insert(s.size);
                    spans.push(s);
                }
                "br" => spans.push(span_of("\n".into(), k.child("rPr"))),
                _ => {}
            }
        }
        let end_size = span_of(String::new(), p.child("endParaRPr")).size;
        let size = first_size.unwrap_or(end_size);
        let has_text = spans.iter().any(|s| !s.text.trim().is_empty());
        let marker = match (&style.bullet, has_text) {
            (Some(Bullet::Char(c)), true) => {
                let mut m = span_of(c.chars().next().map(|c| if ('\u{F000}'..='\u{F0FF}').contains(&c) { '\u{2022}' } else { c }).unwrap_or('\u{2022}').to_string(), None);
                m.size = size * style.bu_size.unwrap_or(1.0);
                m.face = super::paper::Face::Regular;
                if let Some(c) = style.bu_color {
                    m.color = c;
                } else if let Some(s) = spans.first() {
                    m.color = s.color;
                }
                counters.remove(&lvl);
                Some(m)
            }
            (Some(Bullet::Auto(kind, start)), true) => {
                let entry = counters.entry(lvl).or_insert((kind.clone(), start - 1));
                if entry.0 != *kind {
                    *entry = (kind.clone(), start - 1);
                }
                entry.1 += 1;
                let n = entry.1;
                let mut m = span_of(auto_number(kind, n), None);
                m.size = size * style.bu_size.unwrap_or(1.0);
                if let Some(s) = spans.first() {
                    m.color = s.color;
                    m.face = s.face;
                }
                Some(m)
            }
            _ => None,
        };
        // Deeper levels start counting again.
        counters.retain(|l, _| *l <= lvl);
        out.push(PPara {
            spans,
            align: style.align.unwrap_or_default(),
            mar_l: style.mar_l.unwrap_or(0.0),
            indent: style.indent.unwrap_or(0.0),
            marker,
            line: style.line.unwrap_or_default(),
            before: style.before.unwrap_or(Spc::Pts(0.0)),
            after: style.after.unwrap_or(Spc::Pts(0.0)),
            size,
        });
    }
    out
}

struct ParaLay {
    spans: Vec<Span>,
    lines: Vec<Line>,
    rule: LineRule,
    align: Align,
    left: f32,
    first_x: f32,
    marker_x: f32,
    marker: Option<Span>,
    before: f32,
    after: f32,
}

/// Lay paragraphs out in a width. Returns them and their total height.
fn lay_paras(paper: &mut Paper, paras: &[PPara], width: f32, wrap_on: bool, scale: f32, line_cut: f32) -> (Vec<ParaLay>, f32) {
    let mut out = Vec::new();
    let mut total = 0.0;
    for (i, p) in paras.iter().enumerate() {
        let spans: Vec<Span> = p
            .spans
            .iter()
            .map(|s| {
                let mut s = s.clone();
                s.size *= scale;
                s.rise *= scale;
                s
            })
            .collect();
        let marker = p.marker.clone().map(|mut m| {
            m.size *= scale;
            m
        });
        let size = p.size * scale;
        let rule = match p.line {
            LineRule::Auto(m) => LineRule::Auto((m * (1.0 - line_cut)).max(0.3)),
            LineRule::Exact(v) => LineRule::Exact(v * scale),
            LineRule::AtLeast(v) => LineRule::AtLeast(v * scale),
        };
        let left = p.mar_l.max(0.0).min(width * 0.8);
        let marker_x = (p.mar_l + p.indent).max(0.0);
        let mut first_x = if marker.is_some() && p.indent < 0.0 { left } else { marker_x };
        if let Some(m) = &marker {
            let mw = paper.text_width(&m.text, m.face, m.size);
            if first_x < marker_x + mw + m.size * 0.3 {
                first_x = marker_x + mw + m.size * 0.4;
            }
        }
        let first_x = first_x.min(width * 0.9);
        let big = 1e6;
        let (fw, w) = if wrap_on { ((width - first_x).max(8.0), (width - left).max(8.0)) } else { (big, big) };
        let lines = wrap(paper, &spans, fw, w, size);
        let to_pts = |s: Spc| match s {
            Spc::Pts(v) => v * scale,
            Spc::Pct(v) => v * size * super::office::SINGLE,
        };
        let before = if i == 0 { 0.0 } else { to_pts(p.before) };
        let after = to_pts(p.after);
        let h: f32 = lines.iter().map(|l| l.height(rule)).sum();
        total += before + h + after;
        out.push(ParaLay { spans, lines, rule, align: p.align, left, first_x, marker_x, marker, before, after });
    }
    (out, total)
}

/// The path of a preset shape in its box.
fn preset_path(prst: &str, x: f32, y: f32, w: f32, h: f32, adj: Option<f32>) -> Vec<Seg> {
    let m = w.min(h);
    match prst {
        "ellipse" | "circle" => ellipse_path(x, y, w, h),
        "roundRect" => round_rect_path(x, y, w, h, m * adj.unwrap_or(16667.0) / 100000.0),
        "triangle" => polygon(&[(x + w * adj.unwrap_or(50000.0) / 100000.0, y), (x + w, y + h), (x, y + h)]),
        "rtTriangle" => polygon(&[(x, y), (x + w, y + h), (x, y + h)]),
        "diamond" => polygon(&[(x + w / 2.0, y), (x + w, y + h / 2.0), (x + w / 2.0, y + h), (x, y + h / 2.0)]),
        "parallelogram" => {
            let k = m * adj.unwrap_or(25000.0) / 100000.0;
            polygon(&[(x + k, y), (x + w, y), (x + w - k, y + h), (x, y + h)])
        }
        "trapezoid" => {
            let k = m * adj.unwrap_or(25000.0) / 100000.0;
            polygon(&[(x + k, y), (x + w - k, y), (x + w, y + h), (x, y + h)])
        }
        "hexagon" => {
            let k = m * adj.unwrap_or(25000.0) / 100000.0;
            polygon(&[(x + k, y), (x + w - k, y), (x + w, y + h / 2.0), (x + w - k, y + h), (x + k, y + h), (x, y + h / 2.0)])
        }
        "pentagon" | "homePlate" => {
            let k = m * adj.unwrap_or(50000.0) / 100000.0;
            polygon(&[(x, y), (x + w - k, y), (x + w, y + h / 2.0), (x + w - k, y + h), (x, y + h)])
        }
        "chevron" => {
            let k = m * adj.unwrap_or(50000.0) / 100000.0;
            polygon(&[(x, y), (x + w - k, y), (x + w, y + h / 2.0), (x + w - k, y + h), (x, y + h), (x + k, y + h / 2.0)])
        }
        "rightArrow" => {
            let head = m * 0.5;
            polygon(&[(x, y + h * 0.25), (x + w - head, y + h * 0.25), (x + w - head, y), (x + w, y + h / 2.0), (x + w - head, y + h), (x + w - head, y + h * 0.75), (x, y + h * 0.75)])
        }
        "leftArrow" => {
            let head = m * 0.5;
            polygon(&[(x + w, y + h * 0.25), (x + head, y + h * 0.25), (x + head, y), (x, y + h / 2.0), (x + head, y + h), (x + head, y + h * 0.75), (x + w, y + h * 0.75)])
        }
        _ => rect_path(x, y, w, h),
    }
}

/// A freeform shape: its own lines and curves, fitted to the box.
fn custom_path(cust: &Node, x: f32, y: f32, w: f32, h: f32) -> Vec<Seg> {
    let mut out = Vec::new();
    let Some(list) = cust.child("pathLst") else { return rect_path(x, y, w, h) };
    for path in list.children("path") {
        let pw = path.attr_f("w").filter(|v| *v > 0.0).unwrap_or(w * 12700.0);
        let ph = path.attr_f("h").filter(|v| *v > 0.0).unwrap_or(h * 12700.0);
        let pt = |n: &Node| (x + n.attr_f("x").unwrap_or(0.0) / pw * w, y + n.attr_f("y").unwrap_or(0.0) / ph * h);
        let mut last = (x, y);
        for step in path.elems() {
            let pts: Vec<(f32, f32)> = step.children("pt").map(pt).collect();
            match step.name.as_str() {
                "moveTo" => {
                    if let Some(p) = pts.first() {
                        out.push(Seg::Move(p.0, p.1));
                        last = *p;
                    }
                }
                "lnTo" => {
                    if let Some(p) = pts.first() {
                        out.push(Seg::Line(p.0, p.1));
                        last = *p;
                    }
                }
                "cubicBezTo" if pts.len() == 3 => {
                    out.push(Seg::Curve(pts[0].0, pts[0].1, pts[1].0, pts[1].1, pts[2].0, pts[2].1));
                    last = pts[2];
                }
                "quadBezTo" if pts.len() == 2 => {
                    let (c, e) = (pts[0], pts[1]);
                    let c1 = (last.0 + 2.0 / 3.0 * (c.0 - last.0), last.1 + 2.0 / 3.0 * (c.1 - last.1));
                    let c2 = (e.0 + 2.0 / 3.0 * (c.0 - e.0), e.1 + 2.0 / 3.0 * (c.1 - e.1));
                    out.push(Seg::Curve(c1.0, c1.1, c2.0, c2.1, e.0, e.1));
                    last = e;
                }
                "close" => out.push(Seg::Close),
                _ => {}
            }
        }
    }
    if out.is_empty() { rect_path(x, y, w, h) } else { out }
}

// ---------- The whole deck ----------

fn slide_paths(pkg: &mut Package, pres_path: &str, pres: &Node) -> Vec<String> {
    let rels = pkg.rels(pres_path);
    let mut out = Vec::new();
    if let Some(list) = pres.child("sldIdLst") {
        for s in list.children("sldId") {
            // `id` and `r:id` share a name here: the relationship is the second.
            if let Some(t) = s.attrs.iter().rev().find(|(k, _)| k == "id").and_then(|(_, rid)| rels.target(rid)) {
                out.push(t.to_string());
            }
        }
    }
    if out.is_empty() {
        // No list: take the slides in the order of their numbers.
        let mut slides: Vec<(u32, String)> = rels.map.values().filter(|r| r.kind == "slide").map(|r| (r.target.trim_end_matches(".xml").rsplit(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok()).unwrap_or(0), r.target.clone())).collect();
        slides.sort();
        out = slides.into_iter().map(|(_, t)| t).collect();
    }
    out
}

/// A PowerPoint file as a PDF, one page per slide.
pub fn pptx_to_pdf(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    ctx.tick(0.0, "Opening the slides")?;
    let mut pkg = Package::open(input, "PowerPoint")?;
    let pres_path = pkg.rels("").map.values().find(|r| r.kind == "officeDocument").map(|r| r.target.clone()).filter(|t| pkg.has(t)).unwrap_or_else(|| "ppt/presentation.xml".into());
    let Some(pres) = pkg.xml(&pres_path) else {
        return fail("I could not read this PowerPoint file. It may be damaged.");
    };
    let (w, h) = pres
        .child("sldSz")
        .map(|s| (emu(s.attr_f("cx").unwrap_or(9144000.0)), emu(s.attr_f("cy").unwrap_or(6858000.0))))
        .filter(|(w, h)| *w > 20.0 && *h > 20.0)
        .unwrap_or((720.0, 540.0));
    let slides = slide_paths(&mut pkg, &pres_path, &pres);
    let mut deck = Deck { pkg, pics: Pictures::default(), parts: HashMap::new(), masters: HashMap::new(), default_text: vec![Lvl::default(); 9] };
    // The deck's text defaults need colours, which come with the first master.
    let first_master = slides.first().and_then(|s| deck.part(s)).and_then(|s| s.rels.of_kind("slideLayout").map(str::to_string)).and_then(|l| deck.part(&l)).and_then(|l| l.rels.of_kind("slideMaster").map(str::to_string)).and_then(|m| deck.master(&m));
    if let Some(m) = &first_master {
        deck.default_text = list_style(pres.child("defaultTextStyle"), &m.colors);
    }
    let family = first_master.as_ref().and_then(|m| m.colors.theme.minor.clone());
    let paper = Paper::with_book(w, h, font_book(family.as_deref()));
    let mut drawer = Drawer { paper, deck: &mut deck };
    let mut count = 0;
    let total = slides.len().max(1);
    for (i, path) in slides.iter().enumerate() {
        ctx.tick(0.05 + 0.85 * i as f32 / total as f32, &format!("Slide {} of {}", i + 1, slides.len()))?;
        let Some(slide) = drawer.deck.part(path) else { continue };
        if slide.xml.attr("show") == Some("0") {
            continue;
        }
        let layout = slide.rels.of_kind("slideLayout").map(str::to_string).and_then(|l| drawer.deck.part(&l));
        let master = layout.as_ref().and_then(|l| l.rels.of_kind("slideMaster").map(str::to_string)).and_then(|m| drawer.deck.master(&m));
        let Some(master) = master else {
            // A slide with no master: draw it with plain defaults.
            drawer.paper.page();
            count += 1;
            continue;
        };
        drawer.paper.page();
        count += 1;
        let base = SlideCtx { master: &*master, layout: layout.as_deref(), rels: &slide.rels, level: Level::Slide, slide_no: i + 1 };
        drawer.paper.rect(0.0, 0.0, w, h, [1.0; 3]);
        drawer.background(&base, &slide.xml);
        let show = |n: &Node| n.attr("showMasterSp") != Some("0");
        if show(&slide.xml) {
            if layout.as_ref().map(|l| show(&l.xml)).unwrap_or(true) {
                if let Some(tree) = master.part.xml.at(&["cSld", "spTree"]) {
                    let sc = SlideCtx { level: Level::Master, rels: &master.part.rels, ..base };
                    drawer.tree(&sc, tree, Tf::page());
                }
            }
            if let Some(l) = layout.as_deref() {
                if let Some(tree) = l.xml.at(&["cSld", "spTree"]) {
                    let sc = SlideCtx { level: Level::Layout, rels: &l.rels, ..base };
                    drawer.tree(&sc, tree, Tf::page());
                }
            }
        }
        if let Some(tree) = slide.xml.at(&["cSld", "spTree"]) {
            let sc = SlideCtx { level: Level::Slide, ..base };
            drawer.tree(&sc, tree, Tf::page());
        }
    }
    if count == 0 {
        return fail("This presentation has no slides to show.");
    }
    let mut doc = drawer.paper.finish();
    ctx.tick(0.92, "Saving")?;
    let path = pdf::save(&mut doc, &ctx.dir_for(input), &naming::stem(input))?;
    Ok(Outcome { outputs: vec![path], note: Some(pages_note(count)), ..Default::default() })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Fail;
    use super::super::office::fixtures;
    use super::super::office_docx::tests::ctx_run;
    use super::super::testing::TempDir;
    use super::*;
    use std::sync::atomic::AtomicBool;

    const NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn theme() -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office Theme"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="12700"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"#
        )
    }

    fn group_start() -> &'static str {
        "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>"
    }

    fn ph(id: u32, kind: &str, idx: Option<u32>, xfrm: &str, body: &str) -> String {
        let idx = idx.map(|i| format!(" idx=\"{i}\"")).unwrap_or_default();
        let kind = if kind.is_empty() { String::new() } else { format!(" type=\"{kind}\"") };
        format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Placeholder {id}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph{kind}{idx}/></p:nvPr></p:nvSpPr><p:spPr>{xfrm}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>")
    }

    fn xfrm(x: u64, y: u64, w: u64, h: u64) -> String {
        format!("<a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>")
    }

    fn run(text: &str) -> String {
        format!("<a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>{text}</a:t></a:r>")
    }

    fn shape(id: u32, prst: &str, x: u64, y: u64, w: u64, h: u64, fill: &str, text: &str) -> String {
        let body = if text.is_empty() { String::new() } else { format!("<p:txBody><a:bodyPr anchor=\"ctr\"/><a:lstStyle/><a:p><a:pPr algn=\"ctr\"/>{}</a:p></p:txBody>", run(text)) };
        format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Shape {id}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"{prst}\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"{fill}\"/></a:solidFill><a:ln w=\"12700\"><a:solidFill><a:schemeClr val=\"accent1\"><a:lumMod val=\"75000\"/></a:schemeClr></a:solidFill></a:ln></p:spPr>{body}</p:sp>"
        )
    }

    /// A small deck: each title becomes a slide with a title, a bulleted list and, with
    /// `extras`, shapes, a picture, a line and a table.
    pub fn make_pptx(path: &Path, titles: &[&str], extras: bool) {
        let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
        let mut types = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/><Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/><Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>",
        );
        let mut ids = String::new();
        let mut pres_rels = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/theme\" Target=\"theme/theme1.xml\"/>");
        for (i, title) in titles.iter().enumerate() {
            let n = i + 1;
            types.push_str(&format!("<Override PartName=\"/ppt/slides/slide{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"));
            ids.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + n, 9 + n));
            pres_rels.push_str(&format!("<Relationship Id=\"rId{}\" Type=\"{REL}/slide\" Target=\"slides/slide{n}.xml\"/>", 9 + n));
            let list = format!("<a:p>{}</a:p><a:p><a:pPr lvl=\"1\"/>{}</a:p><a:p><a:pPr><a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\"/></a:pPr>{}</a:p><a:p><a:pPr><a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\"/></a:pPr>{}</a:p>", run(&format!("Point for {title}")), run("A deeper point"), run("Numbered one"), run("Numbered two"));
            let mut tree = format!("{}{}{}", group_start(), ph(2, "title", None, "", &format!("<a:p>{}</a:p>", run(title))), ph(3, "", Some(1), "", &list));
            let mut rels = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>");
            if extras {
                tree.push_str(&shape(4, "roundRect", 8_000_000, 4_500_000, 3_000_000, 1_200_000, "FFC000", "Boxed words"));
                tree.push_str(&shape(5, "ellipse", 600_000, 5_200_000, 1_200_000, 1_200_000, "70AD47", ""));
                tree.push_str("<p:cxnSp><p:nvCxnSpPr><p:cNvPr id=\"6\" name=\"Line\"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm flipV=\"1\"><a:off x=\"2000000\" y=\"6000000\"/><a:ext cx=\"5000000\" cy=\"500000\"/></a:xfrm><a:prstGeom prst=\"line\"><a:avLst/></a:prstGeom><a:ln w=\"25400\"><a:solidFill><a:srgbClr val=\"C00000\"/></a:solidFill></a:ln></p:spPr></p:cxnSp>");
                tree.push_str("<p:pic><p:nvPicPr><p:cNvPr id=\"7\" name=\"Picture\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId2\"/><a:srcRect l=\"10000\" r=\"10000\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"9000000\" y=\"1600000\"/><a:ext cx=\"2000000\" cy=\"1500000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>");
                let cell = |t: &str| format!("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p>{}</a:p></a:txBody><a:tcPr/></a:tc>", run(t));
                tree.push_str(&format!(
                    "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"8\" name=\"Table\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"6000000\" y=\"3300000\"/><a:ext cx=\"4000000\" cy=\"740000\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr firstRow=\"1\" bandRow=\"1\"/><a:tblGrid><a:gridCol w=\"2000000\"/><a:gridCol w=\"2000000\"/></a:tblGrid><a:tr h=\"370000\">{}{}</a:tr><a:tr h=\"370000\">{}{}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>",
                    cell("Name"),
                    cell("Score"),
                    cell("Pip"),
                    cell("42")
                ));
                rels.push_str(&format!("<Relationship Id=\"rId2\" Type=\"{REL}/image\" Target=\"../media/image1.png\"/>"));
            }
            rels.push_str("</Relationships>");
            let slide = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sld {NS}><p:cSld><p:spTree>{tree}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>");
            parts.push((format!("ppt/slides/slide{n}.xml"), slide.into_bytes()));
            parts.push((format!("ppt/slides/_rels/slide{n}.xml.rels"), rels.into_bytes()));
        }
        types.push_str("</Types>");
        pres_rels.push_str("</Relationships>");
        let pres = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:presentation {NS} saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx=\"12192000\" cy=\"6858000\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle><a:lvl1pPr><a:defRPr sz=\"1800\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/></a:defRPr></a:lvl1pPr></p:defaultTextStyle></p:presentation>");
        let master_tree = format!(
            "{}{}{}<p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Band\"/><p:cNvSpPr/><p:nvPr userDrawn=\"1\"/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"0\" y=\"6658000\"/><a:ext cx=\"12192000\" cy=\"200000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:schemeClr val=\"accent1\"/></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>",
            group_start(),
            ph(2, "title", None, &xfrm(838200, 365125, 10515600, 1325563), "<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master title style</a:t></a:r></a:p>"),
            ph(3, "body", Some(1), &xfrm(838200, 1825625, 6515600, 4351338), "<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master text styles</a:t></a:r></a:p>")
        );
        let master = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sldMaster {NS}><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"F4F7FB\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree>{master_tree}</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle><a:lvl1pPr algn=\"l\"><a:defRPr sz=\"4000\" b=\"1\"><a:solidFill><a:schemeClr val=\"tx2\"/></a:solidFill><a:latin typeface=\"+mj-lt\"/></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr marL=\"228600\" indent=\"-228600\"><a:spcBef><a:spcPts val=\"1000\"/></a:spcBef><a:buFont typeface=\"Arial\"/><a:buChar char=\"&#8226;\"/><a:defRPr sz=\"2800\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill></a:defRPr></a:lvl1pPr><a:lvl2pPr marL=\"685800\" indent=\"-228600\"><a:buFont typeface=\"Arial\"/><a:buChar char=\"&#8211;\"/><a:defRPr sz=\"2400\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill></a:defRPr></a:lvl2pPr></p:bodyStyle><p:otherStyle><a:lvl1pPr><a:defRPr sz=\"1800\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill></a:defRPr></a:lvl1pPr></p:otherStyle></p:txStyles></p:sldMaster>"
        );
        let master_rels = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/theme\" Target=\"../theme/theme1.xml\"/></Relationships>");
        let layout = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sldLayout {NS} type=\"obj\" preserve=\"1\"><p:cSld name=\"Title and Content\"><p:spTree>{}{}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>",
            group_start(),
            ph(2, "title", None, "", "<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master title style</a:t></a:r></a:p>"),
            ph(3, "", Some(1), "", "<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master text styles</a:t></a:r></a:p>")
        );
        let layout_rels = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>");
        let root_rels = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"ppt/presentation.xml\"/></Relationships>");
        let mut all: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), types.into_bytes()),
            ("_rels/.rels".into(), root_rels.into_bytes()),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            ("ppt/_rels/presentation.xml.rels".into(), pres_rels.into_bytes()),
            ("ppt/slideMasters/slideMaster1.xml".into(), master.into_bytes()),
            ("ppt/slideMasters/_rels/slideMaster1.xml.rels".into(), master_rels.into_bytes()),
            ("ppt/slideLayouts/slideLayout1.xml".into(), layout.into_bytes()),
            ("ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(), layout_rels.into_bytes()),
            ("ppt/theme/theme1.xml".into(), theme().into_bytes()),
        ];
        if extras {
            all.push(("ppt/media/image1.png".into(), fixtures::png(60, 40, [30, 90, 200])));
        }
        all.extend(parts);
        let refs: Vec<(&str, &[u8])> = all.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        fixtures::zip(path, &refs);
    }

    #[test]
    fn every_slide_becomes_a_page_at_the_slide_size() {
        let dir = TempDir::new("pptx-pdf");
        let p = dir.path("deck.pptx");
        make_pptx(&p, &["Welcome aboard", "Second thoughts", "Third time"], true);
        let out = ctx_run(|ctx| pptx_to_pdf(&p, ctx)).unwrap();
        let (text, pages, pictures) = fixtures::read_pdf(&out.outputs[0]);
        assert_eq!(pages, 3);
        let (w, h) = fixtures::page_size(&out.outputs[0]);
        assert!((w - 960.0).abs() < 0.5 && (h - 540.0).abs() < 0.5, "{w} x {h}");
        for word in ["Welcome aboard", "Third time", "Point for Second thoughts", "A deeper point", "1.", "2.", "Numbered two", "Boxed words", "Name", "Score", "Pip", "42"] {
            assert!(text.contains(word), "missing {word:?} in {text}");
        }
        assert!(text.contains('\u{2022}') && text.contains('\u{2013}'), "bullets: {text}");
        // Prompt text on the master and layout is not drawn.
        assert!(!text.contains("Click to edit"), "{text}");
        assert!(pictures >= 1);
    }

    #[test]
    fn placeholders_take_their_place_from_the_master() {
        let dir = TempDir::new("pptx-ph");
        let p = dir.path("deck.pptx");
        make_pptx(&p, &["Only one"], false);
        let mut pkg = Package::open(&p, "PowerPoint").unwrap();
        let slide = pkg.xml("ppt/slides/slide1.xml").unwrap();
        let layout = pkg.xml("ppt/slideLayouts/slideLayout1.xml").unwrap();
        let master = pkg.xml("ppt/slideMasters/slideMaster1.xml").unwrap();
        let title = slide.at(&["cSld", "spTree"]).unwrap().children("sp").next().unwrap();
        let on_layout = find_ph(layout.at(&["cSld", "spTree"]).unwrap(), ph_of(title).unwrap(), true).unwrap();
        let on_master = find_ph(master.at(&["cSld", "spTree"]).unwrap(), ph_of(on_layout).unwrap(), false).unwrap();
        let (r, _, _) = on_master.at(&["spPr", "xfrm"]).and_then(xfrm_of).unwrap();
        assert_eq!(r[0], 838200.0);
        let body = slide.at(&["cSld", "spTree"]).unwrap().children("sp").nth(1).unwrap();
        let on_master = find_ph(master.at(&["cSld", "spTree"]).unwrap(), ph_of(body).unwrap(), false).unwrap();
        assert_eq!(ph_of(on_master).unwrap().attr("type"), Some("body"));
    }

    #[test]
    fn colours_are_worked_out_like_office_does() {
        let cs = Colors { theme: Theme { colors: [("accent1".to_string(), [0.2667, 0.4471, 0.7686])].into_iter().collect(), ..Default::default() }, map: HashMap::new() };
        let el = super::super::office::parse_xml(b"<a:schemeClr val=\"accent1\"><a:lumMod val=\"50000\"/></a:schemeClr>").unwrap();
        let c = cs.color(&el, None).unwrap();
        assert!(c[2] < 0.45 && c[2] > 0.3, "{c:?}");
        let el = super::super::office::parse_xml(b"<a:srgbClr val=\"000000\"><a:tint val=\"50000\"/></a:srgbClr>").unwrap();
        assert!((cs.color(&el, None).unwrap()[0] - 0.5).abs() < 0.01);
        assert_eq!(auto_number("alphaLcParenR", 3), "c)");
        assert_eq!(auto_number("romanUcPeriod", 4), "IV.");
    }

    #[test]
    fn cancel_and_broken_files() {
        let dir = TempDir::new("pptx-bad");
        let p = dir.path("deck.pptx");
        make_pptx(&p, &["One", "Two"], true);
        let cancel = AtomicBool::new(true);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        assert_eq!(pptx_to_pdf(&p, &ctx).unwrap_err(), Fail::Cancelled);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
        let empty = dir.path("empty.pptx");
        make_pptx(&empty, &[], false);
        assert!(matches!(ctx_run(|ctx| pptx_to_pdf(&empty, ctx)), Err(Fail::Msg(m)) if m.contains("no slides")));
    }
}
