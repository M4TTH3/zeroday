//! Reads the code that a macro of a library stands for, see
//! [`Library::macro_means`](zeroday_ast::Library::macro_means).

use zeroday_ast::steps::Part;
use zeroday_ast::{Fits, Kind, NodeId, PlainCode, PlainPattern, PlainQuestion, Tree, Why};

/// What is around the code while we read it.
const START: &str = "fn f() {\n";

/// `inputs` are the names with a `$`. An error says what is wrong with the code.
pub(super) fn read(text: &str, inputs: &[&str]) -> Result<PlainCode, String> {
    // Only a macro can have a `$ok`, so these are usual names here. `text` still has the `$`.
    let code = format!("{START}{}\n}}", text.replace('$', "_"));
    let tree = crate::read(code);
    let mut unread = tree.unread().iter();
    let is_broken = unread.any(|unread| !matches!(unread.why, Why::Macro(_)));
    let Kind::File { items } = tree.kind(tree.root()) else {
        return Err("nobody can read it".to_owned());
    };
    let body = match items[..] {
        [function] if !is_broken => tree.body(function),
        _ => None,
    };
    let Some(body) = body else {
        return Err("this is no complete Rust code".to_owned());
    };
    let mut reader = Reader {
        tree: &tree,
        text,
        inputs,
        names: Vec::new(),
    };
    let is_attribute = |&node: &NodeId| matches!(tree.kind(node), Kind::Attribute { .. });
    if let Some(attribute) = tree.nodes().find(is_attribute) {
        return Err(format!(
            "zeroday does not read attributes such as `{}` there. For a check that not every \
             build has, write `if cfg!(debug_assertions) {{ .. }}`",
            reader.written(attribute)
        ));
    }
    reader.code(body)
}

struct Reader<'a> {
    tree: &'a Tree,
    /// The code as the user wrote it.
    text: &'a str,
    inputs: &'a [&'a str],
    /// The names that the patterns around this code made.
    names: Vec<&'a str>,
}

impl<'a> Reader<'a> {
    /// The text of some code, with each `$`.
    fn written(&self, node: NodeId) -> &'a str {
        let span = self.tree.node(node).span;
        let at = |place: u32| (place as usize).saturating_sub(START.len());
        let text = self.text.get(at(span.start)..at(span.end));
        text.unwrap_or(self.text).trim_end_matches(',')
    }

    fn no<T>(&self, node: NodeId) -> Result<T, String> {
        Err(format!(
            "zeroday cannot use `{}` there. The code can only have the inputs, `if`, `else`, \
             `match`, `return`, `panic!`, `==`, `!=`, `!`, `Ok`, `Err`, `Some`, `None`, blocks and \
             names such as `Poll::Pending`. For any error, write `Err($message)`",
            self.written(node)
        ))
    }

    /// An error if some code gives an `Err(x)` or the like to nobody. Rust does not take that, and
    /// somebody only forgot the `return`.
    fn is_no_value(&self, node: NodeId) -> Result<(), String> {
        let mut todo = vec![node];
        while let Some(node) = todo.pop() {
            match *self.tree.kind(node) {
                Kind::Block { value, .. } => todo.extend(value),
                Kind::If {
                    then, otherwise, ..
                } => todo.extend(otherwise.into_iter().chain([then])),
                Kind::Match { ref arms, .. } => todo.extend(arms),
                Kind::Arm { body, .. } => todo.push(body),
                Kind::Call { callee, .. } if part_of(self.written(callee)).is_some() => {
                    let code = self.written(node);
                    return Err(format!(
                        "nobody gets the `{code}`. Write `return {code}` to leave the function"
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn all(&mut self, nodes: &[NodeId]) -> Result<Vec<PlainCode>, String> {
        nodes.iter().map(|&node| self.code(node)).collect()
    }

    fn boxed(&mut self, node: Option<NodeId>) -> Result<Option<Box<PlainCode>>, String> {
        let code = node.map(|node| self.code(node)).transpose()?;
        Ok(code.map(Box::new))
    }

    fn code(&mut self, node: NodeId) -> Result<PlainCode, String> {
        let tree = self.tree;
        Ok(match *tree.kind(node) {
            Kind::Path { .. } => return self.name(node),
            Kind::Literal(_) => PlainCode::Plain,
            Kind::List { ref items } if items.is_empty() && self.written(node) == "()" => {
                PlainCode::Plain
            }
            Kind::Block {
                label: None,
                ref body,
                value,
            } => {
                for &line in body {
                    self.is_no_value(line)?;
                }
                PlainCode::Block {
                    body: self.all(body)?,
                    value: self.boxed(value)?,
                }
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                if otherwise.is_none() {
                    self.is_no_value(then)?;
                }
                let (condition, is_not) = self.without_not(condition);
                let question = self.question(condition)?;
                let [yes, no] = [self.boxed(Some(then))?, self.boxed(otherwise)?];
                match is_not {
                    false => PlainCode::If { question, yes, no },
                    true => PlainCode::If {
                        question,
                        yes: no,
                        no: yes,
                    },
                }
            }
            Kind::Match { on, ref arms } if !arms.is_empty() => PlainCode::Match {
                on: Box::new(self.code(on)?),
                arms: self.arms(arms)?,
            },
            Kind::Return { value } => PlainCode::Return(self.boxed(value)?),
            Kind::Call { callee, ref args } => match (part_of(self.written(callee)), &args[..]) {
                (Some(part), &[inside]) => PlainCode::Make(part, Box::new(self.code(inside)?)),
                _ => return self.no(node),
            },
            Kind::Macro { path, ref args } if self.written(path) == "panic" => {
                PlainCode::Panic(self.all(args)?)
            }
            _ => return self.no(node),
        })
    }

    fn name(&self, node: NodeId) -> Result<PlainCode, String> {
        let written = self.written(node);
        if let Some(name) = written.strip_prefix('$') {
            return match self.inputs.iter().position(|input| *input == name) {
                Some(number) if name != "_" => Ok(PlainCode::Input(number)),
                _ => Err(format!("the macro has no input called `{written}`")),
            };
        }
        match written {
            "None" => Ok(PlainCode::Missing),
            _ if self.names.contains(&written) => Ok(PlainCode::Name(written.to_owned())),
            // A case of an enum or a constant.
            _ if is_upper(written) => Ok(PlainCode::Plain),
            _ => Err(format!("nobody says what `{written}` is")),
        }
    }

    /// The question without each `!`, and whether a yes is a no for that one.
    fn without_not(&self, mut node: NodeId) -> (NodeId, bool) {
        let mut is_not = false;
        while let Kind::Unary { op, value } = *self.tree.kind(node)
            && self.tree.text(op) == "!"
        {
            (node, is_not) = (value, !is_not);
        }
        (node, is_not)
    }

    fn question(&mut self, node: NodeId) -> Result<PlainQuestion, String> {
        let tree = self.tree;
        let sign = |sign| tree.text(sign);
        Ok(match *tree.kind(node) {
            Kind::Path { .. } => match self.name(node)? {
                PlainCode::Input(number) => PlainQuestion::Input(number),
                _ => return self.no(node),
            },
            Kind::Binary { op, left, right } if matches!(sign(op), "==" | "!=") => {
                let sides = Box::new([self.side(left)?, self.side(right)?]);
                match sign(op) == "==" {
                    true => PlainQuestion::Equal(sides),
                    false => PlainQuestion::NotEqual(sides),
                }
            }
            Kind::Macro { path, .. } if self.written(path) == "cfg" => PlainQuestion::Build,
            _ => return self.no(node),
        })
    }

    /// A side of `a == b`. Nobody would know what a text or a constant in there is.
    fn side(&mut self, node: NodeId) -> Result<PlainCode, String> {
        match self.code(node)? {
            PlainCode::Plain => Err(format!(
                "zeroday cannot compare something with `{}`. It can only compare inputs",
                self.written(node)
            )),
            side => Ok(side),
        }
    }

    fn arms(&mut self, arms: &[NodeId]) -> Result<Vec<(PlainPattern, PlainCode)>, String> {
        let mut found = Vec::with_capacity(arms.len());
        for &arm in arms {
            let Kind::Arm {
                pattern,
                guard: None,
                body,
            } = *self.tree.kind(arm)
            else {
                return self.no(arm);
            };
            let count = self.names.len();
            let pattern = self.pattern(pattern)?;
            found.push((pattern, self.code(body)?));
            self.names.truncate(count);
        }
        Ok(found)
    }

    fn pattern(&mut self, node: NodeId) -> Result<PlainPattern, String> {
        let (path, parts) = match self.tree.kind(node) {
            Kind::Pattern {
                path: Some(path),
                parts,
            } => (self.written(*path), &parts[..]),
            Kind::Path { .. } => (self.written(node), &[][..]),
            _ => {
                let name = self.new_name(node)?;
                let fits = Fits::All;
                return Ok(PlainPattern { fits, name });
            }
        };
        let fits = match (path, part_of(path), parts) {
            ("None", _, []) => Fits::Missing,
            (_, Some(part), [_]) => Fits::Part(part),
            (_, None, [] | [_]) if is_upper(path) && path != "None" => Fits::Other,
            _ => return self.no(node),
        };
        let name = match parts.first() {
            Some(&part) => self.new_name(part)?,
            None => None,
        };
        Ok(PlainPattern { fits, name })
    }

    /// The name that a pattern such as `x` makes, or `None` for a `_`.
    fn new_name(&mut self, node: NodeId) -> Result<Option<String>, String> {
        let written = self.written(node);
        match *self.tree.kind(node) {
            _ if written == "_" => Ok(None),
            Kind::Binding {
                mutable: false,
                inner: None,
                ..
            } if !is_upper(written) && !written.starts_with('$') => {
                self.names.push(written);
                Ok(Some(written.to_owned()))
            }
            _ => self.no(node),
        }
    }
}

fn part_of(name: &str) -> Option<Part> {
    match name {
        "Ok" => Some(Part::Ok),
        "Err" => Some(Part::Error),
        "Some" => Some(Part::Some),
        _ => None,
    }
}

/// Whether this is the name of a case or a constant, such as `Poll::Pending`.
fn is_upper(name: &str) -> bool {
    let last = name.rsplit("::").next().unwrap_or(name);
    last.starts_with(char::is_uppercase)
}
