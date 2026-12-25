//! Lightweight pure-`egui` LaTeX math parser and renderer.
//!
//! Renders display math (`$$...$$`, `\[...\]`) with vertical fractions, vector
//! square-root radicals, stacked operator limits (`\sum`, `\prod`, `\int`, `\lim`),
//! superscripts/subscripts, and safe font-glyph fallbacks (preventing tofu boxes on
//! `egui`'s default built-in fonts). Inline math (`$...$`) formats into a wrapped
//! `egui::text::LayoutJob` using upright operators, italic variables, and offset
//! super/subscripts.

use eframe::egui;
use eframe::egui::text::LayoutJob;
use std::sync::Arc;

/// Visual typography style for a math text run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathTextStyle {
    Italic,
    Upright,
    Bold,
    Operator,
}

/// Parsed node in a simplified LaTeX math AST.
#[derive(Clone, Debug, PartialEq)]
pub enum MathNode {
    Symbol {
        unicode: String,
        fallback: String,
        style: MathTextStyle,
        is_big_op: bool,
    },
    Space(f32),
    Group(Vec<MathNode>),
    Frac {
        num: Vec<MathNode>,
        den: Vec<MathNode>,
    },
    Sqrt {
        index: Option<Vec<MathNode>>,
        body: Vec<MathNode>,
    },
    SupSub {
        base: Vec<MathNode>,
        sup: Option<Vec<MathNode>>,
        sub: Option<Vec<MathNode>>,
        limits: bool,
    },
    Delim {
        left: String,
        right: String,
        body: Vec<MathNode>,
    },
}

/// Returns `(unicode, ascii_fallback, style, is_big_op)` for common LaTeX math commands.
fn lookup_symbol(cmd: &str) -> Option<(&'static str, &'static str, MathTextStyle, bool)> {
    use MathTextStyle::{Operator, Upright};
    let res = match cmd {
        // Greek lowercase
        "alpha" => ("α", "alpha", MathTextStyle::Italic, false),
        "beta" => ("β", "beta", MathTextStyle::Italic, false),
        "gamma" => ("γ", "gamma", MathTextStyle::Italic, false),
        "delta" => ("δ", "delta", MathTextStyle::Italic, false),
        "epsilon" | "varepsilon" => ("ε", "eps", MathTextStyle::Italic, false),
        "zeta" => ("ζ", "zeta", MathTextStyle::Italic, false),
        "eta" => ("η", "eta", MathTextStyle::Italic, false),
        "theta" | "vartheta" => ("θ", "theta", MathTextStyle::Italic, false),
        "iota" => ("ι", "iota", MathTextStyle::Italic, false),
        "kappa" => ("κ", "kappa", MathTextStyle::Italic, false),
        "lambda" => ("λ", "lambda", MathTextStyle::Italic, false),
        "mu" => ("μ", "mu", MathTextStyle::Italic, false),
        "nu" => ("ν", "nu", MathTextStyle::Italic, false),
        "xi" => ("ξ", "xi", MathTextStyle::Italic, false),
        "pi" | "varpi" => ("π", "pi", MathTextStyle::Italic, false),
        "rho" | "varrho" => ("ρ", "rho", MathTextStyle::Italic, false),
        "sigma" | "varsigma" => ("σ", "sigma", MathTextStyle::Italic, false),
        "tau" => ("τ", "tau", MathTextStyle::Italic, false),
        "upsilon" => ("υ", "upsilon", MathTextStyle::Italic, false),
        "phi" | "varphi" => ("φ", "phi", MathTextStyle::Italic, false),
        "chi" => ("χ", "chi", MathTextStyle::Italic, false),
        "psi" => ("ψ", "psi", MathTextStyle::Italic, false),
        "omega" => ("ω", "omega", MathTextStyle::Italic, false),
        // Greek uppercase
        "Gamma" => ("Γ", "Gamma", Upright, false),
        "Delta" => ("Δ", "Delta", Upright, false),
        "Theta" => ("Θ", "Theta", Upright, false),
        "Lambda" => ("Λ", "Lambda", Upright, false),
        "Xi" => ("Ξ", "Xi", Upright, false),
        "Pi" => ("Π", "Pi", Upright, false),
        "Sigma" => ("Σ", "Sigma", Upright, false),
        "Upsilon" => ("Υ", "Upsilon", Upright, false),
        "Phi" => ("Φ", "Phi", Upright, false),
        "Psi" => ("Ψ", "Psi", Upright, false),
        "Omega" => ("Ω", "Omega", Upright, false),
        // Big operators
        "sum" => ("∑", "Σ", Operator, true),
        "prod" => ("∏", "Π", Operator, true),
        "int" => ("∫", "int", Operator, true),
        "iint" => ("∬", "iint", Operator, true),
        "oint" => ("∮", "oint", Operator, true),
        // Named functions (limits-capable for lim/max/min/sup/inf/arg max)
        "lim" => ("lim", "lim", Operator, true),
        "max" => ("max", "max", Operator, true),
        "min" => ("min", "min", Operator, true),
        "sup" => ("sup", "sup", Operator, true),
        "inf" => ("inf", "inf", Operator, true),
        "argmax" => ("arg max", "arg max", Operator, true),
        "argmin" => ("arg min", "arg min", Operator, true),
        "sin" => ("sin", "sin", Operator, false),
        "cos" => ("cos", "cos", Operator, false),
        "tan" => ("tan", "tan", Operator, false),
        "cot" => ("cot", "cot", Operator, false),
        "sec" => ("sec", "sec", Operator, false),
        "csc" => ("csc", "csc", Operator, false),
        "sinh" => ("sinh", "sinh", Operator, false),
        "cosh" => ("cosh", "cosh", Operator, false),
        "tanh" => ("tanh", "tanh", Operator, false),
        "log" => ("log", "log", Operator, false),
        "ln" => ("ln", "ln", Operator, false),
        "exp" => ("exp", "exp", Operator, false),
        "det" => ("det", "det", Operator, false),
        "dim" => ("dim", "dim", Operator, false),
        "ker" => ("ker", "ker", Operator, false),
        "Pr" => ("Pr", "Pr", Operator, false),
        // Binary ops & relations
        "times" => ("×", "x", Upright, false),
        "div" => ("÷", "/", Upright, false),
        "pm" => ("±", "+/-", Upright, false),
        "mp" => ("∓", "-/+", Upright, false),
        "cdot" => ("·", "*", Upright, false),
        "circ" => ("∘", "o", Upright, false),
        "star" => ("*", "*", Upright, false),
        "oplus" => ("⊕", "(+)", Upright, false),
        "otimes" => ("⊗", "(x)", Upright, false),
        "leq" | "le" => ("≤", "<=", Upright, false),
        "geq" | "ge" => ("≥", ">=", Upright, false),
        "neq" | "ne" => ("≠", "!=", Upright, false),
        "approx" => ("≈", "~=", Upright, false),
        "equiv" => ("≡", "==", Upright, false),
        "sim" => ("~", "~", Upright, false),
        "simeq" => ("≃", "~=", Upright, false),
        "propto" => ("∝", "prop", Upright, false),
        "ll" => ("≪", "<<", Upright, false),
        "gg" => ("≫", ">>", Upright, false),
        // Arrows
        "to" | "rightarrow" => ("→", "->", Upright, false),
        "leftarrow" | "gets" => ("←", "<-", Upright, false),
        "leftrightarrow" => ("↔", "<->", Upright, false),
        "Rightarrow" | "implies" => ("⇒", "=>", Upright, false),
        "Leftarrow" => ("⇐", "<=", Upright, false),
        "Leftrightarrow" | "iff" => ("⇔", "<=>", Upright, false),
        "mapsto" => ("↦", "|->", Upright, false),
        // Sets & logic
        "in" => ("∈", "in", Upright, false),
        "notin" => ("∉", "notin", Upright, false),
        "subset" => ("⊂", "sub", Upright, false),
        "subseteq" => ("⊆", "sub=", Upright, false),
        "supset" => ("⊃", "sup", Upright, false),
        "supseteq" => ("⊇", "sup=", Upright, false),
        "cup" => ("∪", "U", Upright, false),
        "cap" => ("∩", "∩", Upright, false),
        "emptyset" | "varnothing" => ("∅", "{}", Upright, false),
        "forall" => ("∀", "forall", Upright, false),
        "exists" => ("∃", "exists", Upright, false),
        "land" | "wedge" => ("∧", "and", Upright, false),
        "lor" | "vee" => ("∨", "or", Upright, false),
        "neg" | "lnot" => ("¬", "not", Upright, false),
        // Misc
        "infty" => ("∞", "inf", Upright, false),
        "partial" => ("∂", "d", Upright, false),
        "nabla" => ("∇", "nabla", Upright, false),
        "dots" | "ldots" => ("…", "...", Upright, false),
        "cdots" => ("⋯", "...", Upright, false),
        "vdots" => ("⋮", ":", Upright, false),
        "prime" => ("′", "'", Upright, false),
        "ell" => ("ℓ", "l", MathTextStyle::Italic, false),
        "degree" => ("°", "deg", Upright, false),
        "%" => ("%", "%", Upright, false),
        "{" => ("{", "{", Upright, false),
        "}" => ("}", "}", Upright, false),
        "_" => ("_", "_", Upright, false),
        "&" => ("&", "&", Upright, false),
        "#" => ("#", "#", Upright, false),
        "$" => ("$", "$", Upright, false),
        _ => return None,
    };
    Some(res)
}

fn map_blackboard_bold(ch: char) -> (&'static str, char) {
    match ch {
        'R' => ("ℝ", 'R'),
        'N' => ("ℕ", 'N'),
        'Z' => ("ℤ", 'Z'),
        'Q' => ("ℚ", 'Q'),
        'C' => ("ℂ", 'C'),
        'E' => ("𝔼", 'E'),
        'P' => ("ℙ", 'P'),
        other => ("", other),
    }
}

struct MathParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> MathParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn parse_seq(&mut self, stop_at_brace: bool, stop_at_right: bool) -> Vec<MathNode> {
        let mut nodes = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '}' && stop_at_brace {
                self.bump();
                break;
            }
            if ch.is_whitespace() {
                self.bump();
                continue;
            }
            if stop_at_right && self.src[self.pos..].starts_with("\\right") {
                break;
            }
            if ch == '^' || ch == '_' {
                let is_sup = ch == '^';
                self.bump();
                let arg = self.parse_script_arg();
                if let Some(last) = nodes.pop() {
                    let limits = node_is_big_op(&last);
                    match last {
                        MathNode::SupSub {
                            base,
                            mut sup,
                            mut sub,
                            limits: existing_limits,
                        } => {
                            if is_sup {
                                sup = Some(arg);
                            } else {
                                sub = Some(arg);
                            }
                            nodes.push(MathNode::SupSub {
                                base,
                                sup,
                                sub,
                                limits: existing_limits,
                            });
                        }
                        other => {
                            let (sup, sub) = if is_sup {
                                (Some(arg), None)
                            } else {
                                (None, Some(arg))
                            };
                            nodes.push(MathNode::SupSub {
                                base: vec![other],
                                sup,
                                sub,
                                limits,
                            });
                        }
                    }
                } else {
                    let (sup, sub) = if is_sup {
                        (Some(arg), None)
                    } else {
                        (None, Some(arg))
                    };
                    nodes.push(MathNode::SupSub {
                        base: Vec::new(),
                        sup,
                        sub,
                        limits: false,
                    });
                }
                continue;
            }
            if let Some(node) = self.parse_atom() {
                nodes.push(node);
            }
        }
        nodes
    }

    fn parse_script_arg(&mut self) -> Vec<MathNode> {
        self.skip_ws();
        if self.peek() == Some('{') {
            self.bump();
            self.parse_seq(true, false)
        } else {
            self.parse_atom().into_iter().collect()
        }
    }

    fn parse_braced_raw(&mut self) -> String {
        self.skip_ws();
        if self.peek() != Some('{') {
            return self.bump().map(|c| c.to_string()).unwrap_or_default();
        }
        self.bump();
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(ch) = self.bump() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    return self.src[start..self.pos - 1].to_string();
                }
            }
        }
        self.src[start..].to_string()
    }

    fn parse_bracket_opt(&mut self) -> Option<Vec<MathNode>> {
        self.skip_ws();
        if self.peek() != Some('[') {
            return None;
        }
        self.bump();
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(ch) = self.bump() {
            if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth -= 1;
                if depth == 0 {
                    let raw = &self.src[start..self.pos - 1];
                    return Some(parse_math(raw));
                }
            }
        }
        None
    }

    fn parse_delim_token(&mut self) -> String {
        self.skip_ws();
        if self.peek() == Some('\\') {
            self.bump();
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c.is_ascii_alphabetic() {
                    self.bump();
                } else {
                    break;
                }
            }
            if start == self.pos {
                return self.bump().map(|c| c.to_string()).unwrap_or_default();
            }
            let cmd = &self.src[start..self.pos];
            return match cmd {
                "{" => "{".into(),
                "}" => "}".into(),
                "|" => "‖".into(),
                "langle" => "<".into(),
                "rangle" => ">".into(),
                "lfloor" => "[".into(),
                "rfloor" => "]".into(),
                "lceil" => "[".into(),
                "rceil" => "]".into(),
                _ => cmd.into(),
            };
        }
        match self.bump() {
            Some('.') => String::new(),
            Some(c) => c.to_string(),
            None => String::new(),
        }
    }

    fn parse_atom(&mut self) -> Option<MathNode> {
        self.skip_ws();
        let ch = self.peek()?;

        if ch == '{' {
            self.bump();
            return Some(MathNode::Group(self.parse_seq(true, false)));
        }

        if ch == '\\' {
            self.bump();
            let Some(next) = self.peek() else {
                return None;
            };
            // Single non-alpha control symbol (`\,`, `\;`, `\!`, `\{`, `\\`, `\ `).
            if !next.is_ascii_alphabetic() {
                self.bump();
                return match next {
                    ',' => Some(MathNode::Space(3.0)),
                    ';' => Some(MathNode::Space(5.0)),
                    ':' => Some(MathNode::Space(4.0)),
                    '!' => Some(MathNode::Space(0.0)),
                    ' ' => Some(MathNode::Space(5.0)),
                    '\\' => Some(MathNode::Space(8.0)),
                    other => {
                        let s = other.to_string();
                        if let Some((u, fb, st, big)) = lookup_symbol(&s) {
                            Some(MathNode::Symbol {
                                unicode: u.into(),
                                fallback: fb.into(),
                                style: st,
                                is_big_op: big,
                            })
                        } else {
                            Some(MathNode::Symbol {
                                unicode: s.clone(),
                                fallback: s,
                                style: MathTextStyle::Upright,
                                is_big_op: false,
                            })
                        }
                    }
                };
            }

            let start = self.pos;
            while let Some(c) = self.peek() {
                if c.is_ascii_alphabetic() {
                    self.bump();
                } else {
                    break;
                }
            }
            let cmd = &self.src[start..self.pos];
            return match cmd {
                "quad" => Some(MathNode::Space(12.0)),
                "qquad" => Some(MathNode::Space(24.0)),
                "frac" | "dfrac" | "tfrac" => {
                    let num = self.parse_script_arg();
                    let den = self.parse_script_arg();
                    Some(MathNode::Frac { num, den })
                }
                "sqrt" => {
                    let index = self.parse_bracket_opt();
                    let body = self.parse_script_arg();
                    Some(MathNode::Sqrt { index, body })
                }
                "left" => {
                    let left = self.parse_delim_token();
                    let body = self.parse_seq(false, true);
                    let right = if self.src[self.pos..].starts_with("\\right") {
                        self.pos += "\\right".len();
                        self.parse_delim_token()
                    } else {
                        String::new()
                    };
                    Some(MathNode::Delim { left, right, body })
                }
                "right" => None,
                "mathrm" | "operatorname" => {
                    let inner = self.parse_script_arg();
                    let mut styled = inner;
                    apply_text_style(&mut styled, MathTextStyle::Upright);
                    Some(MathNode::Group(styled))
                }
                "text" | "textrm" => {
                    let raw = self.parse_braced_raw();
                    Some(MathNode::Symbol {
                        unicode: raw.clone(),
                        fallback: raw,
                        style: MathTextStyle::Upright,
                        is_big_op: false,
                    })
                }
                "mathbf" | "textbf" | "boldsymbol" | "bm" => {
                    let mut styled = self.parse_script_arg();
                    apply_text_style(&mut styled, MathTextStyle::Bold);
                    Some(MathNode::Group(styled))
                }
                "mathit" | "textit" | "mathcal" | "mathscr" => {
                    let mut styled = self.parse_script_arg();
                    apply_text_style(&mut styled, MathTextStyle::Italic);
                    Some(MathNode::Group(styled))
                }
                "mathbb" => {
                    let raw = self.parse_braced_raw();
                    let mut uni = String::new();
                    let mut fb = String::new();
                    for c in raw.chars() {
                        let (u, f) = map_blackboard_bold(c);
                        if u.is_empty() {
                            uni.push(f);
                        } else {
                            uni.push_str(u);
                        }
                        fb.push(f);
                    }
                    Some(MathNode::Symbol {
                        unicode: uni,
                        fallback: fb,
                        style: MathTextStyle::Bold,
                        is_big_op: false,
                    })
                }
                "hat" | "bar" | "tilde" | "vec" | "dot" | "overline" | "underline" => {
                    let inner = self.parse_script_arg();
                    Some(MathNode::Group(inner))
                }
                _ => {
                    if let Some((u, fb, st, big)) = lookup_symbol(cmd) {
                        Some(MathNode::Symbol {
                            unicode: u.into(),
                            fallback: fb.into(),
                            style: st,
                            is_big_op: big,
                        })
                    } else {
                        let s = format!("\\{}", cmd);
                        Some(MathNode::Symbol {
                            unicode: s.clone(),
                            fallback: s,
                            style: MathTextStyle::Upright,
                            is_big_op: false,
                        })
                    }
                }
            };
        }

        // Plain character token.
        self.bump();
        let style = if ch.is_ascii_alphabetic() {
            MathTextStyle::Italic
        } else {
            MathTextStyle::Upright
        };
        let s = match ch {
            '-' => "−".into(), // Use minus sign only if glyph exists (fallback below is `-`).
            other => other.to_string(),
        };
        let fallback = ch.to_string();
        Some(MathNode::Symbol {
            unicode: s,
            fallback,
            style,
            is_big_op: false,
        })
    }
}

fn apply_text_style(nodes: &mut [MathNode], target: MathTextStyle) {
    for node in nodes {
        match node {
            MathNode::Symbol { style, .. } => *style = target,
            MathNode::Group(inner) | MathNode::Delim { body: inner, .. } => {
                apply_text_style(inner, target);
            }
            MathNode::Frac { num, den } => {
                apply_text_style(num, target);
                apply_text_style(den, target);
            }
            MathNode::Sqrt { index, body } => {
                if let Some(i) = index {
                    apply_text_style(i, target);
                }
                apply_text_style(body, target);
            }
            MathNode::SupSub { base, sup, sub, .. } => {
                apply_text_style(base, target);
                if let Some(s) = sup {
                    apply_text_style(s, target);
                }
                if let Some(s) = sub {
                    apply_text_style(s, target);
                }
            }
            MathNode::Space(_) => {}
        }
    }
}

fn node_is_big_op(node: &MathNode) -> bool {
    matches!(node, MathNode::Symbol { is_big_op: true, .. })
}

/// Parses a LaTeX math expression into a simplified AST.
pub fn parse_math(src: &str) -> Vec<MathNode> {
    let mut parser = MathParser::new(src);
    parser.parse_seq(false, false)
}

fn resolve_glyph<'a>(
    ui: &egui::Ui,
    font_id: &egui::FontId,
    unicode: &'a str,
    fallback: &'a str,
) -> &'a str {
    if unicode == fallback {
        return unicode;
    }
    if ui.fonts(|f| f.has_glyphs(font_id, unicode)) {
        unicode
    } else {
        fallback
    }
}

// ==========================================
// INLINE MATH -> LayoutJob
// ==========================================

/// Appends inline LaTeX math (`$...$`) to `job`, using upright operators, italic
/// variables, offset super/subscripts, and glyph-safe Unicode symbol fallbacks.
pub fn append_inline_math(
    job: &mut LayoutJob,
    ui: Option<&egui::Ui>,
    tex: &str,
    size: f32,
    color: egui::Color32,
) {
    let nodes = parse_math(tex);
    append_inline_nodes(job, ui, &nodes, size, color, egui::Align::Center);
}

fn append_inline_nodes(
    job: &mut LayoutJob,
    ui: Option<&egui::Ui>,
    nodes: &[MathNode],
    size: f32,
    color: egui::Color32,
    valign: egui::Align,
) {
    let prop = egui::FontId::proportional(size);
    let make_fmt = |style: MathTextStyle| -> egui::TextFormat {
        let mut fmt = egui::TextFormat::simple(prop.clone(), color);
        fmt.valign = valign;
        match style {
            MathTextStyle::Italic => fmt.italics = true,
            MathTextStyle::Bold => fmt.extra_letter_spacing = 0.12,
            MathTextStyle::Upright | MathTextStyle::Operator => {}
        }
        fmt
    };

    for node in nodes {
        match node {
            MathNode::Symbol {
                unicode,
                fallback,
                style,
                ..
            } => {
                let text = match ui {
                    Some(u) => resolve_glyph(u, &prop, unicode, fallback),
                    None => fallback.as_str(),
                };
                job.append(text, 0.0, make_fmt(*style));
            }
            MathNode::Space(px) => {
                if *px > 0.0 {
                    job.append(" ", 0.0, make_fmt(MathTextStyle::Upright));
                }
            }
            MathNode::Group(inner) => append_inline_nodes(job, ui, inner, size, color, valign),
            MathNode::Frac { num, den } => {
                let small = (size * 0.88).max(9.5);
                append_inline_nodes(job, ui, num, small, color, egui::Align::TOP);
                job.append("/", 0.0, make_fmt(MathTextStyle::Upright));
                append_inline_nodes(job, ui, den, small, color, egui::Align::BOTTOM);
            }
            MathNode::Sqrt { index, body } => {
                if let Some(idx) = index {
                    append_inline_nodes(
                        job,
                        ui,
                        idx,
                        (size * 0.65).max(8.5),
                        color,
                        egui::Align::TOP,
                    );
                }
                let rad = match ui {
                    Some(u) => resolve_glyph(u, &prop, "√", "sqrt"),
                    None => "sqrt",
                };
                job.append(rad, 0.0, make_fmt(MathTextStyle::Upright));
                job.append("(", 0.0, make_fmt(MathTextStyle::Upright));
                append_inline_nodes(job, ui, body, size, color, valign);
                job.append(")", 0.0, make_fmt(MathTextStyle::Upright));
            }
            MathNode::SupSub {
                base, sup, sub, ..
            } => {
                append_inline_nodes(job, ui, base, size, color, valign);
                let script_size = (size * 0.72).max(9.0);
                if let Some(s) = sub {
                    append_inline_nodes(job, ui, s, script_size, color, egui::Align::BOTTOM);
                }
                if let Some(s) = sup {
                    append_inline_nodes(job, ui, s, script_size, color, egui::Align::TOP);
                }
            }
            MathNode::Delim { left, right, body } => {
                if !left.is_empty() {
                    job.append(left, 0.0, make_fmt(MathTextStyle::Upright));
                }
                append_inline_nodes(job, ui, body, size, color, valign);
                if !right.is_empty() {
                    job.append(right, 0.0, make_fmt(MathTextStyle::Upright));
                }
            }
        }
    }
}

// ==========================================
// DISPLAY MATH -> 2D Box Layout + Painter
// ==========================================

enum DrawOp {
    Text {
        x: f32,
        y: f32,
        galley: Arc<egui::Galley>,
    },
    Rect {
        min: egui::Pos2,
        max: egui::Pos2,
        color: egui::Color32,
    },
    Line {
        a: egui::Pos2,
        b: egui::Pos2,
        stroke: egui::Stroke,
    },
}

struct MathBox {
    width: f32,
    ascent: f32,
    descent: f32,
    ops: Vec<DrawOp>,
}

impl MathBox {
    fn height(&self) -> f32 {
        self.ascent + self.descent
    }

    fn shift(&mut self, dx: f32, dy: f32) {
        for op in &mut self.ops {
            match op {
                DrawOp::Text { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                DrawOp::Rect { min, max, .. } => {
                    min.x += dx;
                    min.y += dy;
                    max.x += dx;
                    max.y += dy;
                }
                DrawOp::Line { a, b, .. } => {
                    a.x += dx;
                    a.y += dy;
                    b.x += dx;
                    b.y += dy;
                }
            }
        }
    }
}

fn layout_text_box(
    ui: &egui::Ui,
    text: &str,
    size: f32,
    style: MathTextStyle,
    color: egui::Color32,
) -> MathBox {
    let font = egui::FontId::proportional(size);
    let mut fmt = egui::TextFormat::simple(font, color);
    match style {
        MathTextStyle::Italic => fmt.italics = true,
        MathTextStyle::Bold => fmt.extra_letter_spacing = 0.14,
        MathTextStyle::Upright | MathTextStyle::Operator => {}
    }
    let mut job = LayoutJob::default();
    job.append(text, 0.0, fmt);
    let galley = ui.fonts(|f| f.layout_job(job));
    let w = galley.rect.width();
    let h = galley.rect.height().max(size);
    let ascent = h * 0.72;
    let descent = h - ascent;
    MathBox {
        width: w,
        ascent,
        descent,
        ops: vec![DrawOp::Text {
            x: 0.0,
            y: -ascent,
            galley,
        }],
    }
}

fn layout_seq(ui: &egui::Ui, nodes: &[MathNode], size: f32, color: egui::Color32) -> MathBox {
    let mut x = 0.0f32;
    let mut ascent = size * 0.72;
    let mut descent = size * 0.28;
    let mut ops = Vec::new();

    for node in nodes {
        let mut b = layout_node(ui, node, size, color);
        if b.width == 0.0 && b.ops.is_empty() {
            continue;
        }
        let add_gap = matches!(
            node,
            MathNode::Frac { .. } | MathNode::Sqrt { .. } | MathNode::Delim { .. }
        );
        if add_gap && x > 0.0 {
            x += 2.0;
        }
        b.shift(x, 0.0);
        x += b.width;
        if add_gap {
            x += 2.0;
        }
        ascent = ascent.max(b.ascent);
        descent = descent.max(b.descent);
        ops.extend(b.ops);
    }

    MathBox {
        width: x,
        ascent,
        descent,
        ops,
    }
}

fn layout_node(ui: &egui::Ui, node: &MathNode, size: f32, color: egui::Color32) -> MathBox {
    match node {
        MathNode::Symbol {
            unicode,
            fallback,
            style,
            is_big_op,
        } => {
            let op_size = if *is_big_op && unicode.chars().count() == 1 {
                size * 1.45
            } else {
                size
            };
            let font = egui::FontId::proportional(op_size);
            let text = resolve_glyph(ui, &font, unicode, fallback);
            let mut b = layout_text_box(ui, text, op_size, *style, color);
            // Center tall single-char big operators vertically around the math axis.
            if *is_big_op && unicode.chars().count() == 1 {
                let half = b.height() * 0.5;
                let dy = half - b.ascent + size * 0.18;
                b.shift(0.0, dy);
                b.ascent = half + size * 0.18;
                b.descent = (half - size * 0.18).max(size * 0.25);
            }
            b
        }
        MathNode::Space(px) => MathBox {
            width: *px,
            ascent: 0.0,
            descent: 0.0,
            ops: Vec::new(),
        },
        MathNode::Group(inner) => layout_seq(ui, inner, size, color),
        MathNode::Frac { num, den } => {
            let inner_size = (size * 0.86).max(10.0);
            let mut nb = layout_seq(ui, num, inner_size, color);
            let mut db = layout_seq(ui, den, inner_size, color);
            let pad_x = 4.0;
            let gap_y = 2.5;
            let axis = size * 0.24;
            let bar_w = nb.width.max(db.width) + pad_x * 2.0;

            nb.shift((bar_w - nb.width) * 0.5, -(axis + gap_y + nb.descent));
            db.shift((bar_w - db.width) * 0.5, -(axis - gap_y - db.ascent));

            let ascent = (axis + gap_y + nb.ascent + nb.descent).max(size * 0.72);
            let descent = (gap_y + db.ascent + db.descent - axis).max(size * 0.28);

            let mut ops = Vec::with_capacity(nb.ops.len() + db.ops.len() + 1);
            ops.extend(nb.ops);
            ops.push(DrawOp::Rect {
                min: egui::pos2(0.0, -axis - 0.65),
                max: egui::pos2(bar_w, -axis + 0.65),
                color,
            });
            ops.extend(db.ops);

            MathBox {
                width: bar_w,
                ascent,
                descent,
                ops,
            }
        }
        MathNode::Sqrt { index, body } => {
            let mut bb = layout_seq(ui, body, size, color);
            let mut idx_w = 0.0f32;
            let mut ops = Vec::new();
            let top_y = -bb.ascent - 2.5;
            let bot_y = bb.descent + 1.0;

            if let Some(idx_nodes) = index {
                let mut ib = layout_seq(ui, idx_nodes, (size * 0.62).max(9.0), color);
                ib.shift(0.0, top_y * 0.45 - ib.descent);
                idx_w = (ib.width - 2.0).max(4.0);
                ops.extend(ib.ops);
            }

            let rad_w = (size * 0.55).max(8.0);
            let stroke = egui::Stroke::new(1.25, color);
            let mid_y = (top_y + bot_y) * 0.35;
            let p0 = egui::pos2(idx_w + 1.0, mid_y);
            let p1 = egui::pos2(idx_w + rad_w * 0.38, bot_y);
            let p2 = egui::pos2(idx_w + rad_w, top_y);
            let p3 = egui::pos2(idx_w + rad_w + bb.width + 3.0, top_y);
            ops.push(DrawOp::Line {
                a: p0,
                b: p1,
                stroke,
            });
            ops.push(DrawOp::Line {
                a: p1,
                b: p2,
                stroke,
            });
            ops.push(DrawOp::Line {
                a: p2,
                b: p3,
                stroke,
            });

            bb.shift(idx_w + rad_w + 1.5, 0.0);
            ops.extend(bb.ops);

            MathBox {
                width: idx_w + rad_w + bb.width + 4.0,
                ascent: bb.ascent + 4.0,
                descent: bb.descent + 1.5,
                ops,
            }
        }
        MathNode::SupSub {
            base,
            sup,
            sub,
            limits,
        } => {
            let mut bb = layout_seq(ui, base, size, color);
            let script_size = (size * 0.68).max(9.0);
            if *limits {
                let mut sup_b = sup
                    .as_deref()
                    .map(|s| layout_seq(ui, s, script_size, color));
                let mut sub_b = sub
                    .as_deref()
                    .map(|s| layout_seq(ui, s, script_size, color));
                let max_w = bb
                    .width
                    .max(sup_b.as_ref().map_or(0.0, |b| b.width))
                    .max(sub_b.as_ref().map_or(0.0, |b| b.width));
                let mut ops = Vec::new();
                let mut ascent = bb.ascent;
                let mut descent = bb.descent;

                bb.shift((max_w - bb.width) * 0.5, 0.0);
                ops.extend(bb.ops);

                if let Some(mut sb) = sup_b.take() {
                    let y = -bb.ascent - 1.5 - sb.descent;
                    sb.shift((max_w - sb.width) * 0.5, y);
                    ascent = ascent.max(-y + sb.ascent);
                    ops.extend(sb.ops);
                }
                if let Some(mut sb) = sub_b.take() {
                    let y = bb.descent + 1.5 + sb.ascent;
                    sb.shift((max_w - sb.width) * 0.5, y);
                    descent = descent.max(y + sb.descent);
                    ops.extend(sb.ops);
                }
                MathBox {
                    width: max_w,
                    ascent,
                    descent,
                    ops,
                }
            } else {
                let mut ops = bb.ops;
                let mut max_script_w = 0.0f32;
                let mut ascent = bb.ascent;
                let mut descent = bb.descent;

                if let Some(s) = sup {
                    let mut sb = layout_seq(ui, s, script_size, color);
                    let y = -(bb.ascent * 0.55);
                    sb.shift(bb.width + 0.5, y);
                    max_script_w = max_script_w.max(sb.width);
                    ascent = ascent.max(-y + sb.ascent);
                    ops.extend(sb.ops);
                }
                if let Some(s) = sub {
                    let mut sb = layout_seq(ui, s, script_size, color);
                    let y = bb.descent + size * 0.16;
                    sb.shift(bb.width + 0.5, y);
                    max_script_w = max_script_w.max(sb.width);
                    descent = descent.max(y + sb.descent);
                    ops.extend(sb.ops);
                }

                MathBox {
                    width: bb.width + if max_script_w > 0.0 { max_script_w + 1.0 } else { 0.0 },
                    ascent,
                    descent,
                    ops,
                }
            }
        }
        MathNode::Delim { left, right, body } => {
            let mut bb = layout_seq(ui, body, size, color);
            let delim_size = (bb.height().max(size) * 0.92).min(size * 2.2);
            let mut x = 0.0f32;
            let mut ops = Vec::new();
            let mut ascent = bb.ascent;
            let mut descent = bb.descent;

            if !left.is_empty() {
                let mut lb = layout_text_box(ui, left, delim_size, MathTextStyle::Upright, color);
                lb.shift(0.0, (bb.descent - bb.ascent) * 0.5 - (lb.descent - lb.ascent) * 0.5);
                x += lb.width + 1.0;
                ascent = ascent.max(lb.ascent);
                descent = descent.max(lb.descent);
                ops.extend(lb.ops);
            }
            bb.shift(x, 0.0);
            x += bb.width;
            ops.extend(bb.ops);
            if !right.is_empty() {
                let mut rb = layout_text_box(ui, right, delim_size, MathTextStyle::Upright, color);
                rb.shift(
                    x + 1.0,
                    (bb.descent - bb.ascent) * 0.5 - (rb.descent - rb.ascent) * 0.5,
                );
                x += rb.width + 1.0;
                ascent = ascent.max(rb.ascent);
                descent = descent.max(rb.descent);
                ops.extend(rb.ops);
            }

            MathBox {
                width: x,
                ascent,
                descent,
                ops,
            }
        }
    }
}

/// Shared helper that paints a laid-out [`MathBox`] at `(origin_x, baseline_y)`.
fn paint_math_box(
    painter: &egui::Painter,
    math_box: MathBox,
    origin_x: f32,
    baseline_y: f32,
    fallback_color: egui::Color32,
) {
    for op in math_box.ops {
        match op {
            DrawOp::Text { x, y, galley } => {
                painter.galley(
                    egui::pos2(origin_x + x, baseline_y + y),
                    galley,
                    fallback_color,
                );
            }
            DrawOp::Rect { min, max, color } => {
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(origin_x + min.x, baseline_y + min.y),
                        egui::pos2(origin_x + max.x, baseline_y + max.y),
                    ),
                    0.0,
                    color,
                );
            }
            DrawOp::Line { a, b, stroke } => {
                painter.line_segment(
                    [
                        egui::pos2(origin_x + a.x, baseline_y + a.y),
                        egui::pos2(origin_x + b.x, baseline_y + b.y),
                    ],
                    stroke,
                );
            }
        }
    }
}

/// Renders an inline LaTeX math expression (`$...$`) using the same 2D box layout
/// as display math so subscripts (`X_{a/b}`), superscripts (`x^2`), fractions,
/// and square roots render with accurate vertical offsets in `egui 0.27`.
pub fn render_inline_math(
    ui: &mut egui::Ui,
    tex: &str,
    font_size: f32,
    color: egui::Color32,
) {
    let nodes = parse_math(tex.trim());
    let math_box = layout_seq(ui, &nodes, font_size, color);
    let pad_x = 1.0;
    let total_w = math_box.width + pad_x * 2.0;
    let total_h = math_box.height().max(font_size);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(total_w, total_h), egui::Sense::hover());
    let origin_x = rect.left() + pad_x;
    let baseline_y = rect.top() + math_box.ascent;
    paint_math_box(ui.painter(), math_box, origin_x, baseline_y, color);
    resp.on_hover_text(tex.trim());
}

/// Renders a display math block (`$$...$$` or `\[...\]`) centered inside a subtle framed box.
pub fn render_display_math(
    ui: &mut egui::Ui,
    tex: &str,
    font_size: f32,
    color: egui::Color32,
    bg: egui::Color32,
    border: egui::Color32,
) {
    let nodes = parse_math(tex.trim());
    let math_box = layout_seq(ui, &nodes, (font_size + 1.5).max(13.5), color);
    let pad_y = 8.0;
    let total_h = math_box.height() + pad_y * 2.0;

    egui::Frame::none()
        .fill(bg)
        .stroke(egui::Stroke::new(1.0, border))
        .rounding(6.0)
        .inner_margin(egui::Margin::symmetric(10.0, 2.0))
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            let box_width = math_box.width;
            let render_box = |ui: &mut egui::Ui| {
                let content_w = box_width.max(12.0);
                let target_w = content_w.max(avail_w);
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(target_w, total_h), egui::Sense::hover());
                let origin_x = rect.left() + ((rect.width() - box_width) * 0.5).max(0.0);
                let baseline_y = rect.top() + pad_y + math_box.ascent;
                paint_math_box(ui.painter(), math_box, origin_x, baseline_y, color);
                resp.on_hover_text(tex.trim());
            };

            if box_width > avail_w {
                egui::ScrollArea::horizontal()
                    .id_source(("math_scroll", tex.trim()))
                    .show(ui, render_box);
            } else {
                render_box(ui);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frac_sqrt_and_supsub_limits() {
        let nodes = parse_math(r"\sum_{i=1}^{n} \frac{x_i^2}{\sqrt{y}}");
        assert_eq!(nodes.len(), 2);
        assert!(matches!(
            &nodes[0],
            MathNode::SupSub {
                limits: true,
                sup: Some(_),
                sub: Some(_),
                ..
            }
        ));
        assert!(matches!(&nodes[1], MathNode::Frac { .. }));
    }

    #[test]
    fn parses_subscript_and_style_wrappers() {
        let nodes = parse_math(r"FOO_{a/b}");
        assert_eq!(nodes.len(), 3); // F, O, O_{a/b}
        assert!(matches!(
            &nodes[2],
            MathNode::SupSub {
                sup: None,
                sub: Some(sub_nodes),
                limits: false,
                ..
            } if sub_nodes.len() == 3
        ));

        let wrapped = parse_math(r"\mathrm{FOO}_{a/b}");
        assert!(matches!(
            &wrapped[0],
            MathNode::SupSub {
                sup: None,
                sub: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn renders_display_math_and_inline_math_without_panicking() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_display_math(
                    ui,
                    r"f(x) = \frac{1}{\sigma\sqrt{2\pi}} \sum_{i=1}^{n} (x_i - \mu)^2",
                    14.0,
                    egui::Color32::WHITE,
                    egui::Color32::BLACK,
                    egui::Color32::GRAY,
                );
                let mut job = LayoutJob::default();
                append_inline_math(
                    &mut job,
                    Some(ui),
                    r"\alpha + \beta \leq \gamma^2",
                    14.0,
                    egui::Color32::WHITE,
                );
                ui.label(job);
            });
        });
    }
}
