//! 情景条件的小型表达式语言。
//!
//! 例：`flag.asked_b and rel.B.trust >= 1`、`not knows.player.venue_small`、`task.list >= 3`。
//! 支持 and / or / not、括号、比较运算（>= <= > < == !=）、数字与点分路径。

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Path(Vec<String>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cmp(Box<Expr>, Op, Box<Expr>),
}

#[derive(Debug, Clone, Copy)]
pub enum Op {
    Ge,
    Le,
    Gt,
    Lt,
    Eq,
    Ne,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(String),
    LParen,
    RParen,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '(' {
            out.push(Tok::LParen);
            i += 1;
        } else if ch == ')' {
            out.push(Tok::RParen);
            i += 1;
        } else if "<>=!".contains(ch) {
            let mut op = ch.to_string();
            if i + 1 < c.len() && c[i + 1] == '=' {
                op.push('=');
                i += 1;
            }
            i += 1;
            if op == "=" || op == "!" {
                return Err(format!("无效运算符 {op}"));
            }
            out.push(Tok::Op(op));
        } else if ch.is_ascii_digit() || (ch == '-' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let start = i;
            i += 1;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let t: String = c[start..i].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| format!("无效数字 {t}"))?));
        } else if ch.is_alphanumeric() || ch == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
            }
            out.push(Tok::Ident(c[start..i].iter().collect()));
        } else {
            return Err(format!("无法识别的字符 {ch}"));
        }
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.t.get(self.i), Some(Tok::Ident(s)) if s == kw)
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut l = self.and()?;
        while self.is_kw("or") {
            self.i += 1;
            let r = self.and()?;
            l = Expr::Or(Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut l = self.not()?;
        while self.is_kw("and") {
            self.i += 1;
            let r = self.not()?;
            l = Expr::And(Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn not(&mut self) -> Result<Expr, String> {
        if self.is_kw("not") {
            self.i += 1;
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Expr, String> {
        let l = self.atom()?;
        if let Some(Tok::Op(o)) = self.t.get(self.i).cloned() {
            self.i += 1;
            let op = match o.as_str() {
                ">=" => Op::Ge,
                "<=" => Op::Le,
                ">" => Op::Gt,
                "<" => Op::Lt,
                "==" => Op::Eq,
                "!=" => Op::Ne,
                _ => return Err(format!("无效运算符 {o}")),
            };
            let r = self.atom()?;
            return Ok(Expr::Cmp(Box::new(l), op, Box::new(r)));
        }
        Ok(l)
    }

    fn atom(&mut self) -> Result<Expr, String> {
        match self.t.get(self.i).cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Expr::Num(n))
            }
            Some(Tok::Ident(s)) if !matches!(s.as_str(), "and" | "or" | "not") => {
                self.i += 1;
                Ok(Expr::Path(s.split('.').map(String::from).collect()))
            }
            Some(Tok::LParen) => {
                self.i += 1;
                let e = self.or()?;
                if self.t.get(self.i) != Some(&Tok::RParen) {
                    return Err("缺少右括号".into());
                }
                self.i += 1;
                Ok(e)
            }
            other => Err(format!("表达式不完整，此处遇到 {other:?}")),
        }
    }
}

pub fn parse(s: &str) -> Result<Expr, String> {
    let t = lex(s)?;
    let mut p = Parser { t, i: 0 };
    let e = p.or()?;
    if p.i != p.t.len() {
        return Err("表达式末尾有多余内容".into());
    }
    Ok(e)
}

/// 表达式求值时读取世界状态的接口。布尔值按 1 / 0 处理。
pub trait Env {
    fn get(&self, path: &[String]) -> f64;
}

fn b(v: bool) -> f64 {
    if v {
        1.0
    } else {
        0.0
    }
}

pub fn eval(e: &Expr, env: &dyn Env) -> f64 {
    match e {
        Expr::Num(n) => *n,
        Expr::Path(p) => env.get(p),
        Expr::Not(x) => b(eval(x, env) == 0.0),
        Expr::And(l, r) => b(eval(l, env) != 0.0 && eval(r, env) != 0.0),
        Expr::Or(l, r) => b(eval(l, env) != 0.0 || eval(r, env) != 0.0),
        Expr::Cmp(l, op, r) => {
            let (x, y) = (eval(l, env), eval(r, env));
            b(match op {
                Op::Ge => x >= y,
                Op::Le => x <= y,
                Op::Gt => x > y,
                Op::Lt => x < y,
                Op::Eq => x == y,
                Op::Ne => x != y,
            })
        }
    }
}

/// 收集表达式中引用的全部路径，供情景校验使用。
pub fn paths(e: &Expr, out: &mut Vec<Vec<String>>) {
    match e {
        Expr::Num(_) => {}
        Expr::Path(p) => out.push(p.clone()),
        Expr::Not(x) => paths(x, out),
        Expr::And(l, r) | Expr::Or(l, r) | Expr::Cmp(l, _, r) => {
            paths(l, out);
            paths(r, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct E;
    impl Env for E {
        fn get(&self, p: &[String]) -> f64 {
            match p.join(".").as_str() {
                "rel.B.trust" => 1.0,
                "flag.x" => 1.0,
                _ => 0.0,
            }
        }
    }

    #[test]
    fn evaluates() {
        let t = |s: &str| eval(&parse(s).unwrap(), &E) != 0.0;
        assert!(t("flag.x and rel.B.trust >= 1"));
        assert!(!t("flag.y or rel.B.trust < 0"));
        assert!(t("not (flag.y and flag.x)"));
        assert!(t("rel.B.trust > -1"));
        assert!(parse("rel.B.trust >=").is_err());
        assert!(parse("(flag.x").is_err());
    }
}
