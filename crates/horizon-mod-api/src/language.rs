use super::*;
use std::cell::Cell;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Atom {
    N(f32),
    S(String),
}
impl Atom {
    fn numeric(&self) -> f32 {
        match self {
            Self::N(x) => *x,
            Self::S(_) => 0.,
        }
    }
    fn text(self) -> String {
        match self {
            Self::S(s) => s,
            Self::N(x) => x.to_string(),
        }
    }
}
#[derive(Clone, Default)]
pub(super) struct Vars {
    data: Map<String, Atom>,
    arrays: std::sync::Arc<Map<String, Vec<Atom>>>,
    rng: Cell<u64>,
    fuel: Cell<usize>,
}
impl Vars {
    pub(super) fn with_arrays(arrays: std::sync::Arc<Map<String, Vec<Atom>>>) -> Self {
        Self {
            arrays,
            ..Self::new()
        }
    }
    pub(super) fn new() -> Self {
        Self {
            fuel: Cell::new(8192),
            ..Self::default()
        }
    }
    pub(super) fn insert(&mut self, k: String, n: f32) {
        self.data.insert(k, Atom::N(n));
    }
    fn random(&self) -> f32 {
        let x = self
            .rng
            .get()
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.rng.set(x);
        ((x >> 40) as f32) / 16777216.
    }
    fn spend(&self) -> bool {
        let n = self.fuel.get();
        self.fuel.set(n.saturating_sub(1));
        n > 0
    }
    pub(super) fn reset_budget(&self) {
        self.fuel.set(8192)
    }
}
impl Inputs {
    /// Supply a case-sensitive string input.
    pub fn set_string(&mut self, key: &str, text: &str) -> Result<()> {
        if text.len() > 512 {
            return Err("string limit".into());
        }
        self.0.data.insert(canonical(key), Atom::S(text.into()));
        Ok(())
    }
    /// Supply a numeric or string array. Negative indices select the first element.
    pub fn set_array(&mut self, name: &str, values: &[Value]) -> Result<()> {
        std::sync::Arc::make_mut(&mut self.0.arrays).insert(canonical(name), array(values)?);
        Ok(())
    }
}
pub(super) fn array(values: &[Value]) -> Result<Vec<Atom>> {
    if values.is_empty() || values.len() > 1024 {
        return Err("array length".into());
    }
    values
        .iter()
        .map(|x| match x {
            Value::String(s) if s.len() <= 512 => Ok(Atom::S(s.clone())),
            Value::Bool(b) => Ok(Atom::N(*b as u8 as f32)),
            _ => number(x).map(Atom::N),
        })
        .collect()
}
impl Player {
    /// Seed this player's independent animation RNG.
    pub fn seed(&mut self, id: u128) {
        self.seed_value = (id as u64) ^ ((id >> 64) as u64).rotate_left(29);
        self.vars.rng.set(self.seed_value);
    }
    /// Inspect a persistent numeric variable.
    pub fn number(&self, key: &str) -> Option<f32> {
        match self.vars.data.get(&canonical(key)) {
            Some(Atom::N(n)) => Some(*n),
            _ => None,
        }
    }
    /// Inspect a persistent string variable.
    pub fn string(&self, key: &str) -> Option<&str> {
        match self.vars.data.get(&canonical(key)) {
            Some(Atom::S(s)) => Some(s),
            _ => None,
        }
    }
}
pub(super) fn random(v: &Vars, name: &str, args: [f32; 3]) -> f32 {
    let [x, y, z] = args;
    let dice = name.starts_with("math.die_roll");
    let (count, a, b) = if dice {
        (x.clamp(0., 128.) as usize, y, z)
    } else {
        (1, x, y)
    };
    let (lo, hi) = (a.min(b), a.max(b));
    (0..count)
        .map(|_| {
            let r = v.random();
            if name.ends_with("_integer") {
                let lo = lo.trunc();
                (lo + (r * (hi.trunc() - lo + 1.)).floor()).min(hi.trunc())
            } else {
                lo + r * (hi - lo)
            }
        })
        .sum()
}
impl Expr {
    pub(super) fn eval(&self, f: &Frame, v: &Vars) -> f32 {
        self.atom(f, v).numeric()
    }
    fn atom(&self, f: &Frame, v: &Vars) -> Atom {
        use Atom::*;
        match self {
            Self::Text(s) => S(s.clone()),
            Self::Read(k)
                if !matches!(
                    k.as_str(),
                    "query.anim_time"
                        | "query.state_time"
                        | "query.any_animation_finished"
                        | "query.all_animations_finished"
                ) =>
            {
                v.data
                    .get(k)
                    .or_else(|| f.input.0.data.get(k))
                    .cloned()
                    .unwrap_or(N(0.))
            }
            Self::Default(k, other) => v
                .data
                .get(k)
                .or_else(|| f.input.0.data.get(k))
                .cloned()
                .unwrap_or_else(|| other.atom(f, v)),
            Self::Index(k, idx) => {
                let i = idx.eval(f, v).max(0.) as usize;
                f.input
                    .0
                    .arrays
                    .get(k)
                    .or_else(|| v.arrays.get(k))
                    .and_then(|a| a.get(i % a.len()))
                    .cloned()
                    .unwrap_or(N(0.))
            }
            Self::If(test, a, b) => {
                if test.eval(f, v) != 0. {
                    a.atom(f, v)
                } else {
                    b.atom(f, v)
                }
            }
            Self::Binary(op @ ("+" | "==" | "!="), a, b) => {
                let (a, b) = (a.atom(f, v), b.atom(f, v));
                match *op {
                    "==" => N((a == b) as u8 as f32),
                    "!=" => N((a != b) as u8 as f32),
                    _ => match (a, b) {
                        (N(x), N(y)) => N(finite(x + y)),
                        (a, b) => {
                            let mut s = a.text();
                            let rhs = b.text();
                            if s.len() + rhs.len() <= 512 {
                                s.push_str(&rhs)
                            }
                            S(s)
                        }
                    },
                }
            }
            Self::Block(code, ret) => {
                let mut local = v.clone();
                execute(code, f, &mut local);
                let value = ret.atom(f, &local);
                v.rng.set(local.rng.get());
                v.fuel.set(local.fuel.get());
                value
            }
            _ => N(self.numeric(f, v)),
        }
    }
}

pub(super) enum Statement {
    Assign(String, Expr),
    Loop(Expr, Scripts),
    Each(String, String, Scripts),
    Break,
    Continue,
    When(Expr, Box<Statement>),
}
pub(super) type Scripts = Vec<Statement>;
fn split(s: &str, sep: char) -> Result<Vec<&str>> {
    let mut items = vec![];
    let mut start = 0;
    let mut level = 0i32;
    let mut quoted = false;
    for (i, ch) in s.char_indices() {
        if ch == '\'' {
            quoted = !quoted;
            continue;
        }
        if quoted {
            continue;
        }
        match ch {
            '(' | '{' | '[' => level += 1,
            ')' | '}' | ']' => level -= 1,
            _ => {}
        }
        if !(0..=32).contains(&level) {
            return Err("invalid nesting".into());
        }
        if level == 0 && ch == sep {
            items.push(s[start..i].trim());
            start = i + 1;
        }
    }
    if level != 0 || quoted {
        return Err("unclosed expression".into());
    }
    items.push(s[start..].trim());
    Ok(items)
}
pub(super) fn statements(s: &str) -> Result<Vec<&str>> {
    split(s, ';')
}
fn variable(k: &str, local: bool) -> Result<String> {
    let k = canonical(k.trim());
    if !(k.starts_with("temp.") || !local && k.starts_with("variable."))
        || k.ends_with('.')
        || k.len() > 128
        || !k
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._".contains(&c))
    {
        return Err("invalid assignment".into());
    }
    Ok(k)
}
fn statement(s: &str, local: bool, depth: usize, in_loop: bool) -> Result<Statement> {
    use Statement::*;
    if depth > 8 {
        return Err("script nesting".into());
    }
    if let Some((test, action)) = s.split_once('?') {
        if matches!(action.trim(), "break" | "continue") && in_loop {
            return Ok(When(
                expression(test)?,
                Box::new(statement(action.trim(), local, depth + 1, true)?),
            ));
        }
    }
    if in_loop && s == "break" {
        return Ok(Break);
    }
    if in_loop && s == "continue" {
        return Ok(Continue);
    }
    if let Some((op, rest)) = s
        .split_once('(')
        .filter(|(op, _)| matches!(op.trim(), "loop" | "for_each"))
    {
        let items = split(rest.strip_suffix(')').ok_or("missing )")?, ',')?;
        let body = items
            .last()
            .and_then(|x| x.strip_prefix('{'))
            .and_then(|x| x.strip_suffix('}'))
            .ok_or("missing loop body")?;
        let body = parse(body, local, depth + 1, true)?;
        return match (op.trim(), items.as_slice()) {
            ("loop", [n, _]) => Ok(Loop(expression(n)?, body)),
            ("for_each", [k, array, _]) => Ok(Each(variable(k, local)?, canonical(array), body)),
            _ => Err("loop arguments".into()),
        };
    }
    let (lhs, rhs) = s.split_once('=').ok_or("expected assignment")?;
    let lhs = lhs.trim();
    if let Some(op) = lhs.chars().last().filter(|c| "+-*/".contains(*c)) {
        let key = variable(&lhs[..lhs.len() - 1], local)?;
        Ok(Assign(
            key.clone(),
            expression(&format!("{key}{op}({rhs})"))?,
        ))
    } else {
        Ok(Assign(variable(lhs, local)?, expression(rhs)?))
    }
}
pub(super) fn parse(s: &str, local: bool, depth: usize, in_loop: bool) -> Result<Scripts> {
    if s.len() > 8192 {
        return Err("script size".into());
    }
    let mut code = vec![];
    for line in statements(s)?.into_iter().filter(|x| !x.is_empty()) {
        if code.len() >= 64 {
            return Err("script limit".into());
        }
        code.push(statement(line, local, depth, in_loop)?);
    }
    Ok(code)
}
pub(super) fn scripts(v: &Value) -> Result<Scripts> {
    let lines = if v.is_string() {
        std::slice::from_ref(v)
    } else {
        list(v)?
    };
    let mut code = vec![];
    for line in lines {
        code.extend(parse(
            line.as_str().ok_or("expected script")?,
            false,
            0,
            false,
        )?);
        if code.len() > 64 {
            return Err("script limit".into());
        }
    }
    Ok(code)
}
#[derive(PartialEq)]
enum Flow {
    Next,
    Break,
    Continue,
}
fn execute(code: &Scripts, f: &Frame, v: &mut Vars) -> Flow {
    use Statement::*;
    for stmt in code {
        if !v.spend() {
            return Flow::Break;
        }
        let stmt = match stmt {
            When(test, action) => {
                if test.eval(f, v) == 0. {
                    continue;
                } else {
                    action.as_ref()
                }
            }
            s => s,
        };
        match stmt {
            Assign(key, e) => {
                let value = e.atom(f, v);
                v.data.insert(key.clone(), value);
            }
            Loop(n, body) => {
                for _ in 0..n.eval(f, v).clamp(0., 1024.) as usize {
                    if !v.spend() || execute(body, f, v) == Flow::Break {
                        break;
                    }
                }
            }
            Each(key, array, body) => {
                let count = f
                    .input
                    .0
                    .arrays
                    .get(array)
                    .or_else(|| v.arrays.get(array))
                    .map_or(0, Vec::len);
                for i in 0..count {
                    if !v.spend() {
                        break;
                    }
                    let item = f
                        .input
                        .0
                        .arrays
                        .get(array)
                        .or_else(|| v.arrays.get(array))
                        .unwrap()[i]
                        .clone();
                    v.data.insert(key.clone(), item);
                    if execute(body, f, v) == Flow::Break {
                        break;
                    }
                }
            }
            Break => return Flow::Break,
            Continue => return Flow::Continue,
            When(..) => unreachable!(),
        }
    }
    Flow::Next
}
pub(super) fn run(code: &Scripts, f: &Frame, v: &mut Vars) {
    if code.is_empty() {
        return;
    }
    execute(code, f, v);
    v.data.retain(|k, _| !k.starts_with("temp."));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn play(code: &str) -> Player {
        let json = serde_json::json!({"arrays":{"array.sizes":[1,2,3],"array.names":["Red","Blue"]},"animation_controllers":{"main":{"states":{"default":{"on_entry":code}}}}});
        let root = ModelPart::new(vec![], vec![], PartPose::ZERO);
        std::sync::Arc::new(
            Program::compile(&root, &[json.to_string().as_bytes()], &["main"]).unwrap(),
        )
        .player()
    }
    #[test]
    fn strings_arrays_and_control_flow() {
        let mut p = play(
            "v.label=c.prefix + array.names[3];v.ok=v.label=='fox;Blue';v.total=0;for_each(t.x,array.sizes,{ t.x==2 ? continue; v.total+=t.x; }); loop(100,{v.total+=1; v.total>=7 ? break;});v.first=array.sizes[-2];v.input=array.external[3];",
        );
        let mut input = Inputs::default();
        input.set_string("context.prefix", "fox;").unwrap();
        input
            .set_array("array.external", &[Value::from(7), Value::from(12)])
            .unwrap();
        p.sample(1., &input);
        assert_eq!(p.string("v.label"), Some("fox;Blue"));
        assert_eq!(p.number("v.ok"), Some(1.));
        assert_eq!(p.number("v.total"), Some(7.));
        assert_eq!(p.number("v.first"), Some(1.));
        assert_eq!(p.number("v.input"), Some(12.));
    }
    #[test]
    fn scoped_loop_return_and_budget() {
        let f = Frame {
            input: &Inputs::default(),
            time: 0.,
            any: false,
            all: false,
        };
        let x = expression("t.x=0;loop(3,{loop(2,{t.x+=1;});});return t.x;").unwrap();
        assert_eq!(x.eval(&f, &Vars::new()), 6.);
        let mut p = play("v.x=0;loop(999999,{loop(999999,{v.x+=1;});});");
        p.sample(1., f.input);
        assert!(p.number("v.x").unwrap() < 8192.);
        assert!(expression("loop(5,{v.x=1;});return 1").is_err());
        assert!(expression("array.bad[").is_err());
        assert!(expression("'abc").is_err());
        assert!(scripts(&Value::from("break;")).is_err());
    }
    #[test]
    fn deterministic_per_entity_random() {
        let mut a = play(
            "v.a=math.random(0,1);v.b=math.random_integer(1,6);v.c=math.die_roll_integer(3,1,6);v.d=math.die_roll(3,2,2);",
        );
        let mut b = a.program.player();
        let mut c = a.program.player();
        for (p, id) in [(&mut a, 12), (&mut b, 12), (&mut c, 13)] {
            p.seed(id);
            p.sample(0., &Inputs::default());
            assert!((1.0..=6.).contains(&p.number("v.b").unwrap()));
            assert!((3.0..=18.).contains(&p.number("v.c").unwrap()));
            assert_eq!(p.number("v.d"), Some(6.));
        }
        assert_eq!(a.number("v.a"), b.number("v.a"));
        assert_ne!(a.number("v.a"), c.number("v.a"));
    }
}
