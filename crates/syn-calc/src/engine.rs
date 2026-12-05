//! Вычислительное ядро калькулятора: лексер → парсер (рекурсивный спуск) →
//! вычисление. Выражение вводится «как пишется» (`2+2×3`, `sin(30)`, `5!`,
//! `1/3`, `(1+2)^3`, `√(16)`, `π`, `e`, `ans`), поддерживаются скобки,
//! унарный минус, степень (справа налево), факториал, проценты по правилам
//! калькулятора (`200+10%` = 220) и неявное умножение (`2π`, `3sin(30)`).
//!
//! Ошибки — человекочитаемые строки-ключи для перевода (`t!`).

/// Режим углов тригонометрических функций.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Angle {
    Deg,
    Rad,
}

/// Ошибка вычисления: текст — ключ исходного языка для `t!`.
#[derive(Clone, Debug)]
pub enum CalcError {
    /// Выражение не разбирается (синтаксис).
    Syntax(&'static str),
    /// Разобралось, но посчитать нельзя (деление на ноль, область значений…).
    Math(&'static str),
}

impl CalcError {
    pub fn message(&self) -> &'static str {
        match self {
            CalcError::Syntax(m) => m,
            CalcError::Math(m) => m,
        }
    }
}

// ─── Лексер ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Plus,
    Minus,
    Mul,
    Div,
    Pow,
    LParen,
    RParen,
    Fact,
    Pct,
    Func(&'static str),
    Const(&'static str),
}

/// Словарь функций и констант: печатное имя → внутреннее.
const FUNCS: &[(&str, &str)] = &[
    ("asin(", "asin"),
    ("acos(", "acos"),
    ("atan(", "atan"),
    ("sin(", "sin"),
    ("cos(", "cos"),
    ("tan(", "tan"),
    ("log(", "log"),
    ("ln(", "ln"),
    ("sqrt(", "sqrt"),
    ("√(", "sqrt"),
    ("exp(", "exp"),
    // префиксная форма без скобок: √9, sin30 — разбор ниже, имя без «(»
    ("asin", "asin"),
    ("acos", "acos"),
    ("atan", "atan"),
    ("sin", "sin"),
    ("cos", "cos"),
    ("tan", "tan"),
    ("log", "log"),
    ("ln", "ln"),
    ("sqrt", "sqrt"),
    ("√", "sqrt"),
    ("exp", "exp"),
];

fn lex(src: &str) -> Result<Vec<Tok>, CalcError> {
    let b: Vec<char> = src.chars().collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // число: цифры и точка, необязательный показатель e±NN
        if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            // e±NN — часть числа только если сразу за e идёт число или знак+число
            if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == '+' || b[j] == '-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    while j < b.len() && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    i = j;
                }
            }
            let s: String = b[start..i].iter().collect();
            match s.parse::<f64>() {
                Ok(v) => out.push(Tok::Num(v)),
                Err(_) => return Err(CalcError::Syntax("Неверное число")),
            }
            continue;
        }
        // имя: функция или константа (√ — тоже имя функции)
        if c.is_ascii_alphabetic() || c == 'π' || c == '√' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphabetic() || b[i] == 'π' || b[i] == '√') {
                i += 1;
            }
            let word: String = b[start..i].iter().collect();
            if word == "π" || word == "pi" {
                out.push(Tok::Const("pi"));
            } else if word == "e" || word == "E" {
                // одиночное e/E — число Эйлера; в составе числа уже разобрано выше
                out.push(Tok::Const("e"));
            } else if word == "ans" || word == "ANS" {
                out.push(Tok::Const("ans"));
            } else {
                let lower = word.to_ascii_lowercase();
                match FUNCS.iter().find(|(name, _)| *name == lower) {
                    Some((_, inner)) => out.push(Tok::Func(inner)),
                    None => return Err(CalcError::Syntax("Неизвестное имя")),
                }
            }
            continue;
        }
        let t = match c {
            '+' => Tok::Plus,
            '-' | '−' => Tok::Minus,
            '*' | '×' => Tok::Mul,
            '/' | '÷' => Tok::Div,
            '^' => Tok::Pow,
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            '!' => Tok::Fact,
            '%' => Tok::Pct,
            _ => return Err(CalcError::Syntax("Неизвестный символ")),
        };
        out.push(t);
        i += 1;
    }
    Ok(out)
}

// ─── AST ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
enum Node {
    Num(f64),
    Const(&'static str),
    Bin(Box<Node>, &'static str, Box<Node>),
    Neg(Box<Node>),
    Func(&'static str, Box<Node>),
    Fact(Box<Node>),
    Pct(Box<Node>),
}

/// «Начинает значение» — для неявного умножения (2π, 3sin(30), (1+2)(3+4)).
fn starts_value(t: &Tok) -> bool {
    matches!(t, Tok::Num(_) | Tok::Const(_) | Tok::Func(_) | Tok::LParen)
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

type PErr = CalcError;

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<&Tok> {
        let t = self.toks.get(self.pos);
        self.pos += 1;
        t
    }
    fn eat(&mut self, t: Tok) -> Result<(), PErr> {
        if self.peek() == Some(&t) {
            self.pos += 1;
            Ok(())
        } else {
            Err(CalcError::Syntax("Незавершённое выражение"))
        }
    }

    fn expr(&mut self) -> Result<Node, PErr> {
        let mut left = self.term()?;
        while matches!(self.peek(), Some(Tok::Plus) | Some(Tok::Minus)) {
            let op = match self.next().unwrap() {
                Tok::Plus => "+",
                _ => "-",
            };
            let right = self.term()?;
            left = Node::Bin(Box::new(left), op, Box::new(right));
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Node, PErr> {
        let mut left = self.unary()?;
        loop {
            // явные операторы съедаются, при неявном умножении (2π, 3sin(30))
            // следующий токен — начало правого операнда и остаётся нетронутым
            let op = match self.peek() {
                Some(Tok::Mul) => {
                    self.pos += 1;
                    "*"
                }
                Some(Tok::Div) => {
                    self.pos += 1;
                    "/"
                }
                Some(t) if starts_value(t) => "*",
                _ => break,
            };
            let right = self.unary()?;
            left = Node::Bin(Box::new(left), op, Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Node, PErr> {
        if matches!(self.peek(), Some(Tok::Minus) | Some(Tok::Plus)) {
            let neg = matches!(self.next().unwrap(), Tok::Minus);
            let v = self.unary()?;
            return Ok(if neg { Node::Neg(Box::new(v)) } else { v });
        }
        self.power()
    }

    fn power(&mut self) -> Result<Node, PErr> {
        let base = self.postfix()?;
        if matches!(self.peek(), Some(Tok::Pow)) {
            self.pos += 1;
            // правоассоциативность: 2^3^2 = 2^(3^2)
            let exp = self.unary()?;
            return Ok(Node::Bin(Box::new(base), "^", Box::new(exp)));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Result<Node, PErr> {
        let mut v = self.primary()?;
        loop {
            v = match self.peek() {
                Some(Tok::Fact) => {
                    self.pos += 1;
                    Node::Fact(Box::new(v))
                }
                Some(Tok::Pct) => {
                    self.pos += 1;
                    Node::Pct(Box::new(v))
                }
                _ => break,
            };
        }
        Ok(v)
    }

    fn primary(&mut self) -> Result<Node, PErr> {
        // токен копируем: ссылки из next() держали бы &mut self на всю ветку match
        let tok = self.next().cloned();
        match tok {
            Some(Tok::Num(v)) => Ok(Node::Num(v)),
            Some(Tok::Const(name)) => Ok(Node::Const(name)),
            Some(Tok::Func(name)) => {
                // функция со скобками: sin(30)
                if matches!(self.peek(), Some(Tok::LParen)) {
                    self.pos += 1;
                    let arg = self.expr()?;
                    self.eat(Tok::RParen)?;
                    return Ok(Node::Func(name, Box::new(arg)));
                }
                // без скобок: sin30 — аргумент как унарное выражение
                let arg = self.unary()?;
                Ok(Node::Func(name, Box::new(arg)))
            }
            Some(Tok::LParen) => {
                let inner = self.expr()?;
                self.eat(Tok::RParen)?;
                Ok(inner)
            }
            _ => Err(CalcError::Syntax("Незавершённое выражение")),
        }
    }
}

// ─── Проценты по правилам калькулятора ──────────────────────────────────────
// a + b% → a + a·b/100; a − b% → a − a·b/100; a × b% → a·b/100; a ÷ b% → a·(b/100)⁻¹…

fn adjust_percent(n: Node) -> Node {
    // проценты разбираются ДО рекурсии в правый операнд: иначе Pct уже стал бы
    // дробью и правило «a + b%» не увидело бы процент
    match n {
        Node::Bin(l, op, r) if op == "+" || op == "-" => {
            let l = adjust_percent(*l);
            let r = *r;
            match r {
                // a ± b% → a ± a·b% (Pct и есть b/100 при вычислении)
                Node::Pct(p) => Node::Bin(Box::new(l.clone()), op, Box::new(Node::Bin(Box::new(l.clone()), "*", Box::new(Node::Pct(p))))),
                r => Node::Bin(Box::new(l), op, Box::new(adjust_percent(r))),
            }
        }
        Node::Bin(l, op, r) => {
            let l = adjust_percent(*l);
            // a × b% и a ÷ b%: b% — правый операнд как есть, вложенные — переработать
            let r = *r;
            let r = if matches!(r, Node::Pct(_)) { r } else { adjust_percent(r) };
            Node::Bin(Box::new(l), op, Box::new(r))
        }
        Node::Pct(p) => {
            // одиночный процент: b/100
            let hundred = Node::Num(100.0);
            Node::Bin(Box::new(adjust_percent(*p)), "/", Box::new(hundred))
        }
        other => other,
    }
}

// ─── Парсер целиком ──────────────────────────────────────────────────────────

fn parse(src: &str) -> Result<Node, CalcError> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return Err(CalcError::Syntax("Незавершённое выражение"));
    }
    let mut p = Parser { toks: &toks, pos: 0 };
    let node = p.expr()?;
    if p.pos != toks.len() {
        return Err(CalcError::Syntax("Незавершённое выражение"));
    }
    Ok(adjust_percent(node))
}

// ─── Вычисление ──────────────────────────────────────────────────────────────

fn factorial(v: f64) -> Result<f64, CalcError> {
    if !(0.0..=170.0).contains(&v) || v.fract() != 0.0 {
        return Err(CalcError::Math("Факториал: целое число от 0 до 170"));
    }
    let mut acc = 1.0f64;
    for k in 2..=v as u32 {
        acc *= k as f64;
    }
    Ok(acc)
}

fn to_rad(v: f64, angle: Angle) -> f64 {
    if angle == Angle::Deg { v.to_radians() } else { v }
}
fn from_rad(v: f64, angle: Angle) -> f64 {
    if angle == Angle::Deg { v.to_degrees() } else { v }
}

fn check(v: f64) -> Result<f64, CalcError> {
    if v.is_nan() {
        Err(CalcError::Math("Не определено"))
    } else if v.is_infinite() {
        Err(CalcError::Math("Число вне диапазона"))
    } else {
        Ok(v)
    }
}

fn eval_node(n: &Node, angle: Angle, ans: f64) -> Result<f64, CalcError> {
    Ok(match n {
        Node::Num(v) => *v,
        Node::Const(c) => match *c {
            "pi" => std::f64::consts::PI,
            "e" => std::f64::consts::E,
            "ans" => ans,
            _ => 0.0,
        },
        Node::Bin(l, op, r) => {
            let a = eval_node(l, angle, ans)?;
            let b = eval_node(r, angle, ans)?;
            match *op {
                "+" => check(a + b)?,
                "-" => check(a - b)?,
                "*" => check(a * b)?,
                "/" => {
                    if b == 0.0 {
                        return Err(CalcError::Math("Деление на ноль"));
                    }
                    check(a / b)?
                }
                "^" => {
                    let v = a.powf(b);
                    // (−8)^(1/3) — целый корень: f64 даёт NaN, считаем через знак
                    if v.is_nan() && a < 0.0 && b.fract() != 0.0 {
                        return Err(CalcError::Math("Дробная степень отрицательного числа"));
                    }
                    check(v)?
                }
                _ => 0.0,
            }
        }
        Node::Neg(v) => -eval_node(v, angle, ans)?,
        Node::Func(name, arg) => {
            let x = eval_node(arg, angle, ans)?;
            match *name {
                "sin" => check(to_rad(x, angle).sin())?,
                "cos" => check(to_rad(x, angle).cos())?,
                "tan" => {
                    let t = to_rad(x, angle).tan();
                    if t.abs() > 1e15 {
                        return Err(CalcError::Math("Число вне диапазона"));
                    }
                    check(t)?
                }
                "asin" => {
                    if !(-1.0..=1.0).contains(&x) {
                        return Err(CalcError::Math("Аргумент вне области определения"));
                    }
                    from_rad(x.asin(), angle)
                }
                "acos" => {
                    if !(-1.0..=1.0).contains(&x) {
                        return Err(CalcError::Math("Аргумент вне области определения"));
                    }
                    from_rad(x.acos(), angle)
                }
                "atan" => from_rad(x.atan(), angle),
                "log" => {
                    if x <= 0.0 {
                        return Err(CalcError::Math("Логарифм не определён"));
                    }
                    check(x.log10())?
                }
                "ln" => {
                    if x <= 0.0 {
                        return Err(CalcError::Math("Логарифм не определён"));
                    }
                    check(x.ln())?
                }
                "exp" => check(x.exp())?,
                "sqrt" => {
                    if x < 0.0 {
                        return Err(CalcError::Math("Корень из отрицательного числа"));
                    }
                    check(x.sqrt())?
                }
                _ => 0.0,
            }
        }
        Node::Fact(v) => factorial(eval_node(v, angle, ans)?)?,
        Node::Pct(v) => eval_node(v, angle, ans)? / 100.0,
    })
}

/// Вычислить выражение. `ans` — результат предыдущего «=».
pub fn eval(src: &str, angle: Angle, ans: f64) -> Result<f64, CalcError> {
    let node = parse(src)?;
    eval_node(&node, angle, ans)
}

// ─── Форматирование чисел ────────────────────────────────────────────────────

const SUP: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

fn sup_num(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '0'..='9' => SUP[c as usize - '0' as usize],
            '-' => '⁻',
            '+' => '\u{00A0}', // пропуск «+» у показателя
            _ => c,
        })
        .collect()
}

/// Число для дисплея: разделитель и группировка по языку интерфейса,
/// научная запись со степенью десятка для очень больших и малых.
pub fn format(x: f64) -> String {
    if x.is_nan() {
        return "Не определено".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "∞".into() } else { "−∞".into() };
    }
    if x == 0.0 || x.fract() == 0.0 && x.abs() < 1e15 {
        if x == 0.0 {
            return "0".into();
        }
        let int = format_int(x.trunc() as i128);
        return int;
    }
    let ax = x.abs();
    if ax >= 1e15 || ax < 1e-9 {
        // научная запись: 1,234×10⁹
        let s = format!("{:e}", x);
        let (mant, exp) = s.split_once('e').unwrap_or((s.as_str(), "0"));
        let m: f64 = mant.parse().unwrap_or(0.0);
        let mant_s = trim_zeros(&format!("{m:.6}"));
        let exp_s = exp.trim_start_matches('+');
        return format!("{}×10{}", replace_sep(&mant_s), sup_num(exp_s));
    }
    let s = trim_zeros(&format!("{x:.12}"));
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s.as_str(), None),
    };
    let neg = int.starts_with('-');
    let int_digits = int.trim_start_matches('-');
    let mut g = String::with_capacity(int_digits.len() + 8);
    for (k, c) in int_digits.chars().enumerate() {
        if k > 0 && (int_digits.len() - k) % 3 == 0 {
            g.push('\u{00A0}');
        }
        g.push(c);
    }
    let mut out = String::new();
    if neg {
        out.push('−');
    }
    out.push_str(&g);
    if let Some(f) = frac {
        out.push(synshell_tr::decimal_separator());
        out.push_str(f);
    }
    out
}

/// Число как текст для ввода в выражение: ASCII, точка, без группировки.
pub fn plain(x: f64) -> String {
    if x == x.trunc() && x.abs() < 1e15 && x.is_finite() {
        return format!("{}", x as i128);
    }
    trim_zeros(&format!("{x:.12}"))
}

fn trim_zeros(s: &str) -> String {
    let t = s.trim_end_matches('0');
    if t.ends_with('.') {
        t.trim_end_matches('.').to_string()
    } else {
        t.to_string()
    }
}

fn format_int(v: i128) -> String {
    let neg = v < 0;
    let d = v.unsigned_abs().to_string();
    let mut g = String::with_capacity(d.len() + 8);
    for (k, c) in d.chars().enumerate() {
        if k > 0 && (d.len() - k) % 3 == 0 {
            g.push('\u{00A0}');
        }
        g.push(c);
    }
    if neg {
        format!("−{g}")
    } else {
        g
    }
}

fn replace_sep(s: &str) -> String {
    s.replace('.', &synshell_tr::decimal_separator().to_string())
}

// ─── Правки ввода (кнопки ±, ⌫) ─────────────────────────────────────────────

/// Начало последнего числового токена в строке (конец строки, если его нет).
fn number_start(s: &str) -> Option<usize> {
    let b: Vec<char> = s.chars().collect();
    if b.is_empty() {
        return None;
    }
    let mut i = b.len();
    while i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == '.') {
        i -= 1;
    }
    if i == b.len() {
        return None; // последний токен — не число
    }
    // показатель e±NN — часть числа: знак перед e, цифры/точка перед ним
    if i >= 2 && (b[i - 1] == '+' || b[i - 1] == '-') && (b[i - 2] == 'e' || b[i - 2] == 'E') {
        i -= 2;
        while i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == '.') {
            i -= 1;
        }
    }
    Some(i)
}

/// Стереть последний ввод: по одному знаку, но открывающий токен функции («sin(»)
/// — целиком, чтобы стирание не распыляло его по буквам.
pub fn pop_token(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    if b.is_empty() {
        return String::new();
    }
    for name in ["asin(", "acos(", "atan(", "sin(", "cos(", "tan(", "log(", "ln(", "sqrt(", "√(", "exp("] {
        if s.ends_with(name) {
            return b[..b.len() - name.chars().count()].iter().collect();
        }
    }
    b[..b.len() - 1].iter().collect()
}

/// Сменить знак последнего числа: «−5» → «5», «3+5» → «3−5», «3×5» → «3×−5».
pub fn toggle_sign(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let Some(start) = number_start(s) else {
        return s.to_string();
    };
    if start == 0 {
        return format!("−{s}");
    }
    let prev = b[start - 1];
    if prev == '−' || prev == '-' || prev == '+' {
        let before = if start >= 2 { b[start - 2] } else { ' ' };
        let unary = before.is_whitespace()
            || matches!(before, '+' | '-' | '−' | '×' | '÷' | '*' | '/' | '^' | '(' | '!' | '%');
        if unary && (prev == '−' || prev == '-') {
            // унарный минус — убрать
            let mut out: String = b[..start - 1].iter().collect();
            out.extend(b[start..].iter().collect::<String>().chars());
            return out;
        }
        // бинарный ± — перевернуть
        let mut out: String = b[..start - 1].iter().collect();
        out.push(if prev == '+' { '−' } else { '+' });
        out.extend(b[start..].iter().collect::<String>().chars());
        return out;
    }
    // перед числом оператор или скобка — вставить унарный минус
    let mut out = String::new();
    out.extend(b[..start].iter().collect::<String>().chars());
    out.push('−');
    out.extend(b[start..].iter().collect::<String>().chars());
    out
}

// ─── Тесты ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn v(src: &str) -> f64 {
        eval(src, Angle::Deg, 0.0).unwrap_or_else(|e| panic!("{src}: {}", e.message()))
    }

    #[test]
    fn basic_arithmetic() {
        assert_eq!(v("2+2"), 4.0);
        assert_eq!(v("2+2*3"), 8.0);
        assert_eq!(v("(2+2)*3"), 12.0);
        assert_eq!(v("7÷2"), 3.5);
        assert_eq!(v("2^10"), 1024.0);
        assert_eq!(v("2^3^2"), 512.0); // справа налево
        assert_eq!(v("-5+3"), -2.0);
        assert_eq!(v("3×(4−1)"), 9.0);
        assert_eq!(v("1/3"), 1.0 / 3.0);
        assert_eq!(v("1000000-1"), 999999.0);
    }

    #[test]
    fn implicit_multiplication() {
        assert!((v("2π") - 2.0 * std::f64::consts::PI).abs() < 1e-12);
        assert!((v("3sin(30)") - 1.5).abs() < 1e-12);
        assert!((v("(1+2)(3+4)") - 21.0).abs() < 1e-9);
    }

    #[test]
    fn percent_rules() {
        assert!((v("200+10%") - 220.0).abs() < 1e-9);
        assert!((v("200-10%") - 180.0).abs() < 1e-9);
        assert!((v("200×10%") - 20.0).abs() < 1e-9);
        assert!((v("50%") - 0.5).abs() < 1e-9);
        assert!((v("80÷50%") - 160.0).abs() < 1e-9);
    }

    #[test]
    fn functions_and_constants() {
        assert!((v("sin(30)") - 0.5).abs() < 1e-9);
        assert!((v("cos(60)") - 0.5).abs() < 1e-9);
        assert!((v("tan(45)") - 1.0).abs() < 1e-9);
        assert!((v("asin(0.5)") - 30.0).abs() < 1e-9);
        assert_eq!(v("log(1000)"), 3.0);
        assert!((v("ln(e)") - 1.0).abs() < 1e-9);
        assert_eq!(v("√(16)"), 4.0);
        assert_eq!(v("√16"), 4.0);
        assert_eq!(v("5!"), 120.0);
        assert_eq!(v("0!"), 1.0);
        assert!((v("exp(1)") - std::f64::consts::E).abs() < 1e-12);
        // радианы
        assert!((eval("sin(π/2)", Angle::Rad, 0.0).unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn ans_constant() {
        assert_eq!(eval("ans×2", Angle::Deg, 21.0).unwrap(), 42.0);
        assert_eq!(eval("ans+1", Angle::Deg, 0.0).unwrap(), 1.0);
    }

    #[test]
    fn errors() {
        assert!(matches!(eval("1/0", Angle::Deg, 0.0), Err(CalcError::Math("Деление на ноль"))));
        assert!(eval("5+", Angle::Deg, 0.0).is_err());
        assert!(eval("(2+3", Angle::Deg, 0.0).is_err());
        assert!(eval("", Angle::Deg, 0.0).is_err());
        assert!(eval("sqrt(-1)", Angle::Deg, 0.0).is_err());
        assert!(eval("log(0)", Angle::Deg, 0.0).is_err());
        assert!(eval("2.5!", Angle::Deg, 0.0).is_err());
        assert!(eval("181!", Angle::Deg, 0.0).is_err());
        assert!(eval("abc", Angle::Deg, 0.0).is_err());
    }

    #[test]
    fn float_noise_is_rounded() {
        assert_eq!(format(0.1 + 0.2), "0,3");
        assert_eq!(format(1.0 / 3.0), "0,333333333333");
        assert_eq!(format(2.0), "2");
        assert_eq!(format(-1234567.0), "−1\u{00A0}234\u{00A0}567");
        assert_eq!(format(0.0), "0");
    }

    #[test]
    fn scientific_format() {
        let s = format(1.5e20);
        assert!(s.starts_with("1,5×10²"), "{s}");
        let s = format(6.02e-10);
        assert!(s.contains("×10⁻"), "{s}");
    }

    #[test]
    fn token_aware_backspace() {
        assert_eq!(pop_token("2+2*3"), "2+2*");
        // стирание посимвольное, а функция своим токеном: «sin(» целиком
        assert_eq!(pop_token("sin(30)"), "sin(30");
        assert_eq!(pop_token("sin(30"), "sin(3");
        assert_eq!(pop_token("sin("), "");
        assert_eq!(pop_token("2π"), "2");
        assert_eq!(pop_token("ans+1"), "ans+");
        assert_eq!(pop_token("1.5e3+2"), "1.5e3+");
        assert_eq!(pop_token("1e-5×2"), "1e-5×");
        assert_eq!(pop_token("5"), "");
        assert_eq!(pop_token(""), "");
    }

    #[test]
    fn sign_toggle() {
        assert_eq!(toggle_sign("−5"), "5");
        assert_eq!(toggle_sign("5"), "−5");
        assert_eq!(toggle_sign("3+5"), "3−5");
        assert_eq!(toggle_sign("3−5"), "3+5");
        assert_eq!(toggle_sign("3×5"), "3×−5");
        assert_eq!(toggle_sign("(5"), "(−5");
        assert_eq!(toggle_sign("abc"), "abc");
    }
}