//! The small language a binding is written in: what a window shows, or when a light is lit, as a sum of signals.
//! `round(ship.speed)`, `ship.gear == "DEPLOYED"`, `"T" + mmss(nav.time_to_go)`, `cautions + warnings`, `health ?? 0`.
//!
//! It only reads signals and does arithmetic: no loops, no variables, nothing outside the signals it's given. A signal
//! the game doesn't give right now is missing, and so is anything worked out from it, except through `??` (use the
//! right side instead), `has(x)` (on/off), or `if()`. Text compares without case. A single `=` means `==`, and `and`,
//! `or`, `not` mean `&&`, `||`, `!`.
use crate::signals::{Signals, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Lit(Value),
    Name(String),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Or,
    And,
    Else,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

/// (name, fewest arguments, most, what it does): for checking and for the editor's help.
pub const FUNCTIONS: [(&str, usize, usize, &str); 18] = [
    ("round", 1, 2, "round(x) whole, round(x, 1) to one decimal"),
    ("floor", 1, 1, "floor(x) rounded down"),
    ("ceil", 1, 1, "ceil(x) rounded up"),
    ("abs", 1, 1, "abs(x) without its sign"),
    ("min", 1, 8, "min(a, b, ...) the smallest"),
    ("max", 1, 8, "max(a, b, ...) the largest"),
    ("clamp", 3, 3, "clamp(x, low, high) kept between low and high"),
    ("if", 2, 3, "if(test, then, else)"),
    ("has", 1, 1, "has(x) on while x isn't missing"),
    ("pad", 2, 3, "pad(x, 4) padded on the left to 4 characters, with 0 for a number (or pad(x, 4, \" \"))"),
    ("mmss", 1, 1, "mmss(seconds) as minutes:seconds"),
    ("upper", 1, 1, "upper(text) in capitals"),
    ("lower", 1, 1, "lower(text) in small letters"),
    ("left", 2, 2, "left(text, 4) its first 4 characters"),
    ("right", 2, 2, "right(text, 4) its last 4 characters"),
    ("text", 1, 1, "text(x) as text"),
    ("num", 1, 1, "num(text) as a number"),
    ("len", 1, 1, "len(text) how many characters"),
];

// ------------------------------------------------------------------------------------------------- reading

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Text(String),
    Name(String),
    Sym(&'static str),
}

const SYMS: [&str; 20] =
    ["??", "||", "&&", "==", "!=", "<=", ">=", "<", ">", "=", "+", "-", "*", "/", "%", "!", "(", ")", ",", "&"];

fn tokens(src: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            out.push(Tok::Num(s.parse().map_err(|_| format!("{s} isn't a number"))?));
        } else if ch == '"' || ch == '\'' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return Err("a text in quotes isn't closed".into()),
                    Some(&c) if c == ch => break,
                    Some('\\') if i + 1 < chars.len() => {
                        s.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    Some(&c) => s.push(c),
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Text(s));
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.')) {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            if s.ends_with('.') {
                return Err(format!("{s} ends with a dot"));
            }
            out.push(match s.to_ascii_lowercase().as_str() {
                "and" => Tok::Sym("&&"),
                "or" => Tok::Sym("||"),
                "not" => Tok::Sym("!"),
                _ => Tok::Name(s),
            });
        } else {
            let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
            let Some(sym) = SYMS.iter().find(|s| rest.starts_with(**s)) else {
                return Err(format!("{ch:?} can't be used here"));
            };
            i += sym.chars().count();
            out.push(Tok::Sym(match *sym {
                "=" => "==",
                "&" => "&&",
                s => s,
            }));
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek_sym(&self) -> Option<&'static str> {
        match self.toks.get(self.at) {
            Some(Tok::Sym(s)) => Some(s),
            _ => None,
        }
    }

    fn eat(&mut self, sym: &str) -> bool {
        if self.peek_sym() == Some(sym) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[(&str, Op)]; 6] = [
            &[("??", Op::Else)],
            &[("||", Op::Or)],
            &[("&&", Op::And)],
            &[("==", Op::Eq), ("!=", Op::Ne), ("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)],
            &[("+", Op::Add), ("-", Op::Sub)],
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Rem)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        'more: loop {
            for (sym, op) in LEVELS[level] {
                if self.eat(sym) {
                    let right = self.binary(level + 1)?;
                    left = Expr::Bin(*op, Box::new(left), Box::new(right));
                    continue 'more;
                }
            }
            return Ok(left);
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat("+") {
            return self.unary();
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let Some(tok) = self.toks.get(self.at).cloned() else { return Err("it ends too soon".into()) };
        self.at += 1;
        match tok {
            Tok::Num(n) => Ok(Expr::Lit(Value::Num(n))),
            Tok::Text(s) => Ok(Expr::Lit(Value::Text(s))),
            Tok::Sym("(") => {
                let e = self.binary(0)?;
                if !self.eat(")") {
                    return Err("a ( isn't closed".into());
                }
                Ok(e)
            }
            Tok::Sym(s) => Err(format!("{s} can't start a value")),
            Tok::Name(name) => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "true" | "on" => return Ok(Expr::Lit(Value::Bool(true))),
                    "false" | "off" => return Ok(Expr::Lit(Value::Bool(false))),
                    _ => {}
                }
                if !self.eat("(") {
                    return Ok(Expr::Name(name));
                }
                let Some(f) = FUNCTIONS.iter().find(|f| f.0 == lower) else {
                    return Err(format!("{name}() isn't a function"));
                };
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.binary(0)?);
                        if self.eat(")") {
                            break;
                        }
                        if !self.eat(",") {
                            return Err(format!("{name}( isn't closed"));
                        }
                    }
                }
                if args.len() < f.1 || args.len() > f.2 {
                    return Err(f.3.to_string());
                }
                Ok(Expr::Call(lower, args))
            }
        }
    }
}

/// Read a binding. The error says what's wrong in a few words, for the editor.
pub fn parse(src: &str) -> Result<Expr, String> {
    if src.chars().count() > 400 {
        return Err("it's too long".into());
    }
    let mut p = Parser { toks: tokens(src)?, at: 0 };
    if p.toks.is_empty() {
        return Err("it's empty".into());
    }
    let e = p.binary(0)?;
    match p.toks.get(p.at) {
        None => Ok(e),
        Some(t) => Err(format!("{} wasn't expected there", show(t))),
    }
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Num(n) => Value::Num(*n).text(),
        Tok::Text(s) => format!("\"{s}\""),
        Tok::Name(s) => s.clone(),
        Tok::Sym(s) => s.to_string(),
    }
}

// ------------------------------------------------------------------------------------------------- working out

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Num(n) => Some(*n),
        Value::Bool(b) => Some(*b as u8 as f64),
        Value::Text(s) => s.trim().parse().ok(),
    }
}

fn finite(n: f64) -> Option<Value> {
    n.is_finite().then_some(Value::Num(n))
}

fn compare(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Text(x), Value::Text(y)) => Some(x.to_lowercase().cmp(&y.to_lowercase())),
        (Value::Text(x), other) | (other, Value::Text(x)) if x.trim().parse::<f64>().is_err() => {
            let o = other.text().to_lowercase();
            let x = x.to_lowercase();
            Some(if matches!(a, Value::Text(_)) { x.cmp(&o) } else { o.cmp(&x) })
        }
        _ => num(a)?.partial_cmp(&num(b)?),
    }
}

impl Expr {
    pub fn eval(&self, s: &Signals) -> Option<Value> {
        match self {
            Expr::Lit(v) => Some(v.clone()),
            Expr::Name(n) => s.get(n).cloned(),
            Expr::Not(e) => Some(Value::Bool(!e.eval(s)?.truthy())),
            Expr::Neg(e) => finite(-num(&e.eval(s)?)?),
            Expr::Bin(op, a, b) => {
                match op {
                    Op::Else => return a.eval(s).or_else(|| b.eval(s)),
                    Op::And => {
                        let l = a.eval(s)?.truthy();
                        return Some(Value::Bool(l && b.eval(s)?.truthy()));
                    }
                    Op::Or => {
                        let l = a.eval(s)?.truthy();
                        return Some(Value::Bool(l || b.eval(s)?.truthy()));
                    }
                    _ => {}
                }
                let (x, y) = (a.eval(s)?, b.eval(s)?);
                use std::cmp::Ordering::*;
                match op {
                    Op::Eq => Some(Value::Bool(compare(&x, &y)? == Equal)),
                    Op::Ne => Some(Value::Bool(compare(&x, &y)? != Equal)),
                    Op::Lt => Some(Value::Bool(compare(&x, &y)? == Less)),
                    Op::Le => Some(Value::Bool(compare(&x, &y)? != Greater)),
                    Op::Gt => Some(Value::Bool(compare(&x, &y)? == Greater)),
                    Op::Ge => Some(Value::Bool(compare(&x, &y)? != Less)),
                    Op::Add if matches!(x, Value::Text(_)) || matches!(y, Value::Text(_)) => {
                        Some(Value::Text(format!("{}{}", x.text(), y.text())))
                    }
                    Op::Add => finite(num(&x)? + num(&y)?),
                    Op::Sub => finite(num(&x)? - num(&y)?),
                    Op::Mul => finite(num(&x)? * num(&y)?),
                    Op::Div => finite(num(&x)? / num(&y)?),
                    Op::Rem => finite(num(&x)?.rem_euclid(num(&y)?)),
                    Op::Else | Op::And | Op::Or => None,
                }
            }
            Expr::Call(f, args) => call(f, args, s),
        }
    }

    /// The signal names it reads.
    pub fn names(&self, out: &mut Vec<String>) {
        match self {
            Expr::Lit(_) => {}
            Expr::Name(n) => out.push(n.clone()),
            Expr::Not(e) | Expr::Neg(e) => e.names(out),
            Expr::Bin(_, a, b) => {
                a.names(out);
                b.names(out);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.names(out)),
        }
    }
}

fn call(f: &str, args: &[Expr], s: &Signals) -> Option<Value> {
    let arg = |i: usize| args.get(i).and_then(|a| a.eval(s));
    let n = |i: usize| arg(i).as_ref().and_then(num);
    let text = |i: usize| arg(i).map(|v| v.text());
    let count = |i: usize| n(i).map(|x| x.clamp(0.0, 1000.0) as usize);
    match f {
        "round" => {
            let p = 10f64.powi(n(1).unwrap_or(0.0).clamp(0.0, 6.0) as i32);
            finite((n(0)? * p).round() / p)
        }
        "floor" => finite(n(0)?.floor()),
        "ceil" => finite(n(0)?.ceil()),
        "abs" => finite(n(0)?.abs()),
        "min" | "max" => {
            let all: Option<Vec<f64>> = (0..args.len()).map(n).collect();
            let all = all?;
            let pick = if f == "min" {
                all.iter().cloned().fold(f64::INFINITY, f64::min)
            } else {
                all.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
            };
            finite(pick)
        }
        "clamp" => {
            let (x, lo, hi) = (n(0)?, n(1)?, n(2)?);
            finite(x.max(lo).min(hi))
        }
        "if" => {
            if arg(0)?.truthy() {
                arg(1)
            } else {
                arg(2)
            }
        }
        "has" => Some(Value::Bool(arg(0).is_some())),
        "pad" => {
            let v = arg(0)?;
            let width = count(1)?.min(40);
            let fill = match text(2) {
                Some(t) => t.chars().next().unwrap_or(' '),
                None if matches!(v, Value::Num(_)) => '0',
                None => ' ',
            };
            let t = v.text();
            let (sign, digits) = match t.strip_prefix('-') {
                Some(d) if fill == '0' => ("-", d.to_string()),
                _ => ("", t.clone()),
            };
            let short = width.saturating_sub(sign.len() + digits.chars().count());
            Some(Value::Text(format!("{sign}{}{digits}", fill.to_string().repeat(short))))
        }
        "mmss" => {
            let secs = n(0)?;
            if secs < 0.0 {
                return None;
            }
            let secs = secs as i64;
            Some(Value::Text(format!("{}:{:02}", (secs / 60).min(99_999), secs % 60)))
        }
        "upper" => Some(Value::Text(text(0)?.to_uppercase())),
        "lower" => Some(Value::Text(text(0)?.to_lowercase())),
        "left" => Some(Value::Text(text(0)?.chars().take(count(1)?).collect())),
        "right" => {
            let t: Vec<char> = text(0)?.chars().collect();
            let k = count(1)?.min(t.len());
            Some(Value::Text(t[t.len() - k..].iter().collect()))
        }
        "text" => Some(Value::Text(text(0)?)),
        "num" => finite(n(0)?),
        "len" => Some(Value::Num(text(0)?.chars().count() as f64)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signals() -> Signals {
        let mut s = Signals::default();
        s.num("ship.speed", Some(212.4));
        s.num("ship.g", Some(-1.26));
        s.text("ship.gear", Some("DEPLOYED"));
        s.flag("power.SHLD", Some(true));
        s.flag("power.WPN", Some(false));
        s.num("nav.time_to_go", Some(754.0));
        s.text("time.hhmm", Some("0905"));
        s.num("cautions", Some(2.0));
        s
    }

    fn run(src: &str) -> Option<Value> {
        parse(src).unwrap_or_else(|e| panic!("{src}: {e}")).eval(&signals())
    }

    fn txt(src: &str) -> String {
        run(src).map(|v| v.text()).unwrap_or_else(|| "<missing>".into())
    }

    #[test]
    fn numbers_and_text() {
        assert_eq!(txt("round(ship.speed)"), "212");
        assert_eq!(txt("round(ship.g * 10)"), "-13");
        assert_eq!(txt("round(ship.speed, 1)"), "212.4");
        assert_eq!(txt("1 + 2 * 3"), "7");
        assert_eq!(txt("(1 + 2) * 3"), "9");
        assert_eq!(txt("-ship.g"), "1.26");
        assert_eq!(txt("10 % 4"), "2");
        assert_eq!(txt("\"T\" + mmss(nav.time_to_go)"), "T12:34");
        assert_eq!(txt("pad(7, 3)"), "007");
        assert_eq!(txt("pad(-7, 4)"), "-007");
        assert_eq!(txt("pad('ab', 4)"), "  ab");
        assert_eq!(txt("left(upper('shield'), 4)"), "SHIE");
        assert_eq!(txt("right(time.hhmm, 2)"), "05");
        assert_eq!(txt("clamp(cautions * 30, 0, 20)"), "20");
        assert_eq!(txt("max(1, cautions, 0.5)"), "2");
        assert_eq!(txt("len(ship.gear)"), "8");
    }

    #[test]
    fn on_off() {
        assert_eq!(run("ship.gear == \"deployed\""), Some(Value::Bool(true)));
        assert_eq!(run("ship.gear = 'RETRACTED'"), Some(Value::Bool(false)));
        assert_eq!(run("power.SHLD and not power.WPN"), Some(Value::Bool(true)));
        assert_eq!(run("power.WPN || cautions > 1"), Some(Value::Bool(true)));
        assert_eq!(run("ship.speed >= 212.4 && ship.speed < 300"), Some(Value::Bool(true)));
        assert_eq!(run("cautions == '2'"), Some(Value::Bool(true)));
        assert_eq!(txt("if(power.SHLD, 'UP', 'DOWN')"), "UP");
    }

    #[test]
    fn missing_signals_stay_missing_unless_asked() {
        assert_eq!(run("round(ship.altitude)"), None);
        assert_eq!(run("ship.altitude + 1"), None);
        assert_eq!(run("ship.altitude > 10"), None);
        assert_eq!(txt("ship.altitude ?? 0"), "0");
        assert_eq!(run("has(ship.altitude)"), Some(Value::Bool(false)));
        assert_eq!(run("1 / 0"), None);
        // a test that's already decided doesn't need the other side
        assert_eq!(run("power.WPN and ship.altitude > 1"), Some(Value::Bool(false)));
        assert_eq!(run("power.SHLD or ship.altitude > 1"), Some(Value::Bool(true)));
    }

    #[test]
    fn mistakes_are_explained() {
        for (src, says) in [
            ("round(", "ends too soon"),
            ("bogus(1)", "isn't a function"),
            ("round(1, 2, 3)", "round(x) whole"),
            ("1 +", "ends too soon"),
            ("'open", "isn't closed"),
            ("1 2", "wasn't expected"),
            ("ship.", "ends with a dot"),
            ("a $ b", "can't be used"),
            ("", "empty"),
        ] {
            let e = parse(src).expect_err(src);
            assert!(e.contains(says), "{src}: {e}");
        }
    }

    #[test]
    fn it_lists_what_it_reads() {
        let mut n = Vec::new();
        parse("if(power.SHLD, round(ship.speed), cautions)").unwrap().names(&mut n);
        assert_eq!(n, ["power.SHLD", "ship.speed", "cautions"]);
    }
}
