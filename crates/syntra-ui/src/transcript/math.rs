use super::*;
use syntra_gfx::text::{FontFamily, FontStyle};
mod grid;

const MAX_LEN: usize = 2048;
const MAX_DEPTH: usize = 14;
const MAX_ATOMS: usize = 384;

enum Shape {
    Glyph(String, FontStyle),
    Rule(f32, f32),
    Radical(f32, f32, f32),
    Sign(char, f32, f32, f32),
}

struct Mark {
    x: f32,
    y: f32,
    shape: Shape,
}

#[derive(Default)]
struct Boxed {
    width: f32,
    ascent: f32,
    descent: f32,
    marks: Vec<Mark>,
}

impl Boxed {
    fn insert(&mut self, child: Self, x: f32, dy: f32) {
        self.width = self.width.max(x + child.width);
        self.ascent = self.ascent.max(child.ascent - dy);
        self.descent = self.descent.max(child.descent + dy);
        self.marks.extend(child.marks.into_iter().map(|mut mark| {
            mark.x += x;
            mark.y += dy;
            mark
        }));
    }

    fn rule(&mut self, x: f32, y: f32, width: f32, thickness: f32) {
        self.marks.push(Mark { x, y, shape: Shape::Rule(width, thickness) });
    }

    fn scripts(&mut self, upper: Option<Self>, lower: Option<Self>, limits: bool, em: f32) {
        let w = self.width;
        let above = self.ascent;
        let below = self.descent;
        if limits {
            let width = w.max(upper.as_ref().map_or(0., |b| b.width)).max(lower.as_ref().map_or(0., |b| b.width));
            for mark in &mut self.marks {
                mark.x += (width - w) * 0.5;
            }
            if let Some(top) = upper {
                let x = (width - top.width) * 0.5;
                let y = -(above + top.descent + em * 0.06);
                self.insert(top, x, y);
            }
            if let Some(bottom) = lower {
                let x = (width - bottom.width) * 0.5;
                let y = below + bottom.ascent + em * 0.06;
                self.insert(bottom, x, y);
            }
            self.width = width + em * 0.12;
        } else {
            let top = upper.as_ref().map_or(0., |b| b.descent);
            let up = (em * 0.46).max(above - 0.42 * em).max(top + em * 0.19);
            if let Some(top) = upper {
                self.insert(top, w + em * 0.045, -up);
            }
            if let Some(bottom) = lower {
                let down = (0.25 * em).max(below - 0.03 * em).max(bottom.ascent + top - up + em * 0.12);
                self.insert(bottom, w + em * 0.03, down);
            }
        }
    }
}

struct Parser<'s, 'a, 'g, B: TextBackend> {
    input: &'s str,
    ui: &'a mut Ui<'g, B>,
    display: bool,
    remaining: usize,
    min_size: f32,
}

impl<'s, B: TextBackend> Parser<'s, '_, '_, B> {
    fn next(&mut self) -> Option<char> {
        let c = self.input.chars().next()?;
        self.input = &self.input[c.len_utf8()..];
        Some(c)
    }

    fn token(&mut self) -> Option<&'s str> {
        self.remaining = self.remaining.checked_sub(1)?;
        let text = self.input;
        if self.next()? != '\\' {
            return Some(&text[..text.len() - self.input.len()]);
        }
        let count = self.input.bytes().take_while(u8::is_ascii_alphabetic).count();
        if count == 0 {
            self.next()?;
        } else {
            self.input = &self.input[count..];
        }
        Some(&text[..text.len() - self.input.len()])
    }

    fn smaller(&self, em: f32) -> f32 {
        (em * 0.72).max(self.min_size)
    }

    fn row(&mut self, em: f32, depth: usize, terminator: Option<char>) -> Option<Boxed> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut row = Boxed::default();
        loop {
            self.input = self.input.trim_start();
            if self.input.is_empty() {
                if terminator.is_some() {
                    return None;
                }
                break;
            }
            if let Some(rest) = terminator.and_then(|end| self.input.strip_prefix(end)) {
                self.input = rest;
                break;
            }
            let large = self.input.starts_with("\\sum") || self.input.starts_with("\\prod") || self.input.starts_with("\\lim");
            let mut item = self.atom(em, depth)?;
            let mut lower = None;
            let mut upper = None;
            loop {
                self.input = self.input.trim_start();
                let slot = if self.input.starts_with('^') {
                    &mut upper
                } else if self.input.starts_with('_') {
                    &mut lower
                } else {
                    break;
                };
                if slot.is_some() {
                    return None;
                }
                self.next()?;
                *slot = Some(self.atom(self.smaller(em), depth + 1)?);
            }
            if upper.is_some() || lower.is_some() {
                item.scripts(upper, lower, large && self.display, em);
            }
            row.insert(item, row.width, 0.);
        }
        Some(row)
    }

    fn glyph(&mut self, value: &str, em: f32, italic: bool) -> Boxed {
        let mut style = FontStyle::new(FontFamily::Serif, em, false);
        style.italic = italic;
        let metrics = self.ui.gfx.metrics(style);
        let width = self.ui.gfx.measure(value, style);
        let spacing = if matches!(value, "=" | "<" | ">" | "≈" | "≤" | "≥" | "≠" | "→" | "⇒" | "∈" | "∉" | "⊂" | "⊆" | "⊃" | "⊇" | "⊥" | "∥" | "⇔" | "↦" | "↔" | "⇐" | "∼" | "≃" | "≅" | "∝") {
            em * 0.23
        } else if matches!(value, "+" | "−" | "±" | "×" | "·" | "÷" | "∪" | "∩") {
            em * 0.14
        } else {
            0.
        };
        Boxed { width: width + 2. * spacing, ascent: metrics.ascent, descent: metrics.descent, marks: vec![Mark { x: spacing, y: 0., shape: Shape::Glyph(value.into(), style) }] }
    }

    fn atom(&mut self, em: f32, depth: usize) -> Option<Boxed> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.input = self.input.trim_start();
        let token = self.token()?;
        let thickness = (0.06 * em).max(1.);
        match token {
            "{" => self.row(em, depth + 1, Some('}')),
            "}" | "^" | "_" | "$" | "#" | "%" | "&" => None,
            "\\begin" => self.array(em, depth),
            "\\binom" | "\\dbinom" | "\\tbinom" => {
                let child = if token == "\\dbinom" || self.display && depth == 0 && token != "\\tbinom" { em } else { self.smaller(em) };
                let top = self.atom(child, depth + 1)?;
                let bottom = self.atom(child, depth + 1)?;
                grid::arrange(vec![vec![top], vec![bottom]], "pmatrix", em)
            }
            "\\hat" | "\\vec" | "\\bar" | "\\overline" | "\\underline" => {
                let mut out = self.atom(em, depth + 1)?;
                if out.marks.is_empty() || out.width < thickness {
                    return None;
                }
                let top = -out.ascent - 0.06 * em;
                if token == "\\underline" {
                    out.descent += 0.1 * em;
                    out.rule(0., out.descent, out.width, thickness);
                    out.descent += thickness;
                } else if token == "\\hat" || token == "\\vec" {
                    if out.width > em * 40. {
                        return None;
                    }
                    let sign = if token == "\\hat" { '^' } else { '→' };
                    let h = em * 0.23;
                    out.marks.push(Mark { x: 0., y: top - h, shape: Shape::Sign(sign, out.width, h, thickness) });
                    out.ascent = -top + h + thickness;
                } else {
                    out.rule(0., top, out.width, thickness);
                    out.ascent = -top + thickness;
                }
                Some(out)
            }
            "\\mathbb" => {
                let (letter, rest) = self.input.trim_start().strip_prefix('{')?.split_once('}')?;
                let symbol = match letter {
                    "C" => "ℂ",
                    "H" => "ℍ",
                    "N" => "ℕ",
                    "P" => "ℙ",
                    "Q" => "ℚ",
                    "R" => "ℝ",
                    "Z" => "ℤ",
                    _ => return None,
                };
                self.input = rest;
                Some(self.glyph(symbol, em, false))
            }
            "\\frac" | "\\dfrac" | "\\tfrac" => {
                let child = if token == "\\dfrac" || self.display && depth == 0 && token != "\\tfrac" { em } else { self.smaller(em) };
                let top = self.atom(child, depth + 1)?;
                let bottom = self.atom(child, depth + 1)?;
                let mut out = Boxed::default();
                let w = top.width.max(bottom.width) + em * 0.28;
                let mid = -0.25 * em;
                let gap = em * 0.12 + thickness * 0.5;
                let (x, y) = ((w - top.width) * 0.5, mid - gap - top.descent);
                out.insert(top, x, y);
                let (x, y) = ((w - bottom.width) * 0.5, mid + gap + bottom.ascent);
                out.insert(bottom, x, y);
                out.rule(0., mid, w, thickness);
                out.width = w;
                Some(out)
            }
            "\\sqrt" => {
                let mut out = Boxed::default();
                let mut offset = 0.;
                if let Some(rest) = self.input.strip_prefix('[') {
                    self.input = rest;
                    let index = self.row(self.smaller(self.smaller(em)), depth + 1, Some(']'))?;
                    offset = (index.width - em * 0.25).max(0.);
                    out.insert(index, 0., -em * 0.48);
                }
                let body = self.atom(em, depth + 1)?;
                let rise = body.ascent + em * 0.11;
                let h = rise + body.descent;
                let w = 0.76 * em;
                out.marks.push(Mark { x: offset, y: -rise, shape: Shape::Radical(w, h, thickness) });
                out.rule(offset + w, -rise, body.width + em * 0.16, thickness);
                out.insert(body, offset + w + em * 0.08, 0.);
                out.width += em * 0.08;
                out.ascent = out.ascent.max(rise + thickness);
                Some(out)
            }
            "\\text" | "\\mathrm" | "\\operatorname" => {
                let (label, rest) = self.input.trim_start().strip_prefix('{')?.split_once('}')?;
                if label.contains(['{', '\\', '\n']) {
                    return None;
                }
                self.input = rest;
                Some(self.glyph(label, em, false))
            }
            "\\left" | "\\right" => self.atom(em, depth + 1),
            "\\quad" | "\\qquad" | "\\," | "\\:" | "\\;" | "\\ " => {
                let scale = match token {
                    "\\quad" => 1.,
                    "\\qquad" => 2.,
                    _ => 0.18,
                };
                Some(Boxed { width: scale * em, ..Default::default() })
            }
            "\\sum" | "\\prod" | "\\int" | "\\iint" | "\\iiint" | "\\oint" => {
                let value = match token {
                    "\\sum" => "∑",
                    "\\prod" => "∏",
                    "\\int" => "∫",
                    "\\iint" => "∬",
                    "\\iiint" => "∭",
                    _ => "∮",
                };
                let large = self.display && depth == 0;
                let glyph = self.glyph(value, if large { em * 1.52 } else { em * 1.08 }, false);
                let dy = (glyph.ascent - glyph.descent) * 0.5 - em * 0.25;
                let mut out = Boxed::default();
                out.insert(glyph, 0., dy);
                Some(out)
            }
            "\\sin" | "\\cos" | "\\tan" | "\\arcsin" | "\\arccos" | "\\arctan" | "\\sinh" | "\\cosh" | "\\tanh" | "\\cot" | "\\lim" | "\\log" | "\\ln" | "\\exp" | "\\max" | "\\min" | "\\det" | "\\gcd" | "\\sup" | "\\inf" => Some(self.glyph(&token[1..], em, false)),
            _ => {
                let glyph = match token {
                    "\\alpha" => "α",
                    "\\beta" => "β",
                    "\\gamma" => "γ",
                    "\\delta" => "δ",
                    "\\epsilon" => "ε",
                    "\\varepsilon" => "ϵ",
                    "\\zeta" => "ζ",
                    "\\eta" => "η",
                    "\\theta" => "θ",
                    "\\iota" => "ι",
                    "\\kappa" => "κ",
                    "\\lambda" => "λ",
                    "\\mu" => "μ",
                    "\\nu" => "ν",
                    "\\xi" => "ξ",
                    "\\pi" => "π",
                    "\\rho" => "ρ",
                    "\\sigma" => "σ",
                    "\\tau" => "τ",
                    "\\upsilon" => "υ",
                    "\\phi" => "ϕ",
                    "\\varphi" => "φ",
                    "\\chi" => "χ",
                    "\\psi" => "ψ",
                    "\\omega" => "ω",
                    "\\Gamma" => "Γ",
                    "\\Delta" => "Δ",
                    "\\Theta" => "Θ",
                    "\\Lambda" => "Λ",
                    "\\Xi" => "Ξ",
                    "\\Pi" => "Π",
                    "\\Sigma" => "Σ",
                    "\\Phi" => "Φ",
                    "\\Psi" => "Ψ",
                    "\\Omega" => "Ω",
                    "\\infty" => "∞",
                    "\\partial" => "∂",
                    "\\nabla" => "∇",
                    "\\cdot" => "·",
                    "\\times" => "×",
                    "\\div" => "÷",
                    "\\pm" => "±",
                    "\\leq" | "\\le" => "≤",
                    "\\geq" | "\\ge" => "≥",
                    "\\neq" | "\\ne" => "≠",
                    "\\approx" => "≈",
                    "\\equiv" => "≡",
                    "\\to" | "\\rightarrow" => "→",
                    "\\Rightarrow" | "\\implies" => "⇒",
                    "\\Leftarrow" => "⇐",
                    "\\Leftrightarrow" | "\\iff" => "⇔",
                    "\\leftrightarrow" => "↔",
                    "\\mapsto" => "↦",
                    "\\perp" => "⊥",
                    "\\parallel" => "∥",
                    "\\circ" => "∘",
                    "\\propto" => "∝",
                    "\\sim" => "∼",
                    "\\simeq" => "≃",
                    "\\cong" => "≅",
                    "\\subset" => "⊂",
                    "\\subseteq" => "⊆",
                    "\\supset" => "⊃",
                    "\\supseteq" => "⊇",
                    "\\emptyset" | "\\varnothing" => "∅",
                    "\\land" | "\\wedge" => "∧",
                    "\\lor" | "\\vee" => "∨",
                    "\\neg" | "\\lnot" => "¬",
                    "\\otimes" => "⊗",
                    "\\oplus" => "⊕",
                    "\\langle" => "⟨",
                    "\\rangle" => "⟩",
                    "\\lvert" | "\\rvert" | "\\vert" => "|",
                    "\\lVert" | "\\rVert" | "\\Vert" | "\\|" => "‖",
                    "\\leftarrow" => "←",
                    "\\in" => "∈",
                    "\\notin" => "∉",
                    "\\cup" => "∪",
                    "\\cap" => "∩",
                    "\\forall" => "∀",
                    "\\exists" => "∃",
                    "\\ldots" | "\\dots" => "…",
                    "\\cdots" => "⋯",
                    "\\{" => "{",
                    "\\}" => "}",
                    "\\%" => "%",
                    "\\$" => "$",
                    "-" => "−",
                    s if s.starts_with('\\') || s.chars().any(char::is_control) => return None,
                    _ => token,
                };
                Some(self.glyph(glyph, em, glyph.chars().next().is_some_and(char::is_alphabetic)))
            }
        }
    }
}

pub(super) struct Formula {
    pub span: usize,
    content: Boxed,
    pub source: String,
}

impl Formula {
    pub fn width(&self) -> f32 {
        self.content.width
    }
    pub fn heap(&self) -> usize {
        self.source.capacity()
            + self.content.marks.capacity() * size_of::<Mark>()
            + self
                .content
                .marks
                .iter()
                .map(|m| match &m.shape {
                    Shape::Glyph(s, _) => s.capacity(),
                    _ => 0,
                })
                .sum::<usize>()
    }

    pub fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, left: f32, baseline: f32, color: Color) {
        for mark in &self.content.marks {
            let (x, y) = (left + mark.x, baseline + mark.y);
            match &mark.shape {
                Shape::Glyph(value, font) => {
                    ui.gfx.text(x, y, value, *font, color, f32::INFINITY);
                }
                Shape::Rule(width, thickness) => ui.gfx.dl.rect(Rect::new(x, y - thickness * 0.5, *width, *thickness), color),
                Shape::Sign(sign, width, height, thickness) => {
                    let points: &[(f32, f32)] = match sign {
                        '[' | ']' => &[(1., 0.), (0., 0.), (0., 1.), (1., 1.)],
                        '(' | ')' => &[(1., 0.), (0.5, 0.10), (0.15, 0.28), (0., 0.5), (0.15, 0.72), (0.5, 0.90), (1., 1.)],
                        '{' => &[(1., 0.), (0.65, 0.03), (0.5, 0.09), (0.5, 0.43), (0.35, 0.48), (0., 0.50), (0.35, 0.52), (0.5, 0.57), (0.5, 0.91), (0.65, 0.97), (1., 1.)],
                        '^' => &[(0., 1.), (0.5, 0.), (1., 1.)],
                        _ => {
                            let head = width.min(0.9 * height);
                            ui.gfx.dl.polyline(&[(x, y + height * 0.5), (x + width, y + height * 0.5), (x + width - head, y), (x + width, y + height * 0.5), (x + width - head, y + height)], *thickness, color);
                            continue;
                        }
                    };
                    let line: smallvec::SmallVec<[_; 12]> = points.iter().map(|&(dx, dy)| (x + width * if matches!(sign, ')' | ']') { 1. - dx } else { dx }, y + dy * height)).collect();
                    ui.gfx.dl.polyline(&line, *thickness, color);
                }
                Shape::Radical(w, h, thickness) => {
                    let points = [(x, y + h * 0.59), (x + w * 0.23, y + h * 0.5), (x + w * 0.47, y + h * 0.96), (x + w, y)];
                    ui.gfx.dl.polyline(&points, *thickness, color);
                }
            }
        }
    }
}

pub(super) fn prepare<B: TextBackend>(ui: &mut Ui<'_, B>, source: std::borrow::Cow<'_, Rich>, role: TextRole, width: f32) -> (Rich, Vec<Formula>, f32) {
    let mut height = ui.line_height(role);
    if !source.runs.iter().any(|r| r.style.math.is_some()) {
        return (source.into_owned(), Vec::new(), height);
    }
    let _trace = syntra_gfx::diagnostics::span("math.layout");
    let mut rich = Rich::default();
    let mut formulas = Vec::new();
    let base = ui.style(role);
    let metrics = ui.gfx.metrics(base);
    let shift = metrics.ascent - metrics.descent;
    let mut budget = 8192usize;
    for run in &source.runs {
        let text = &source.text[run.shown.clone()];
        let parsed = run.style.math.and_then(|display| {
            if text.len() > MAX_LEN || formulas.len() >= 64 {
                return None;
            }
            budget = budget.checked_sub(text.len())?;
            let delimiter = if display { "$$" } else { "$" };
            let input = text.strip_prefix(delimiter)?.strip_suffix(delimiter)?;
            if input.trim().is_empty() || !display && (input.trim() != input || input.contains('\n') || input.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'))) {
                return None;
            }
            let em = base.px() * if display { 1.25 } else { 1. };
            let mut parser = Parser { input, ui, display, remaining: MAX_ATOMS, min_size: base.px() * 0.52 };
            let content = parser.row(em, 0, None)?;
            if content.marks.is_empty() || content.ascent + content.descent > em * 12. || !display && content.width > width {
                return None;
            }
            Some(content)
        });
        if let Some(content) = parsed {
            height = height.max((2. * content.ascent - shift).max(2. * content.descent + shift).ceil() + 2.);
            let span = rich.runs.len();
            rich.push("\u{fffc}", run.source.clone(), &run.style);
            formulas.push(Formula { span, content, source: text.to_owned() });
        } else {
            rich.push(text, run.source.clone(), &run.style);
        }
    }
    (rich, formulas, height)
}
