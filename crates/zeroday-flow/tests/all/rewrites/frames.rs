//! Ways to write the same thing in other words.

/// A rewrite puts a value into other code, and gets the same one out again.
///
/// `$e` is the value, `$t` its type, and `$n` a number, so that each name is new. With `$s`,
/// it goes around all the code so far. `$c` ends the function that this is in.
pub struct Rewrite {
    pub name: &'static str,
    /// Functions and types that it needs.
    pub items: &'static str,
    /// Runs before the value is read.
    pub before: &'static str,
    pub value: &'static str,
    /// Comes after everything that follows, such as a `}`.
    pub after: &'static str,
    /// The only type it works for.
    pub only: Option<&'static str>,
}

impl Rewrite {
    const fn with(self, items: &'static str) -> Self {
        Self { items, ..self }
    }

    const fn text(self) -> Self {
        Self {
            only: Some("String"),
            ..self
        }
    }

    /// Whether it goes around the code before it.
    pub fn is_around(&self) -> bool {
        self.before.contains("$s") || self.items.contains("$s")
    }

    /// Whether everything that follows is in it.
    pub fn has_rest(&self) -> bool {
        !self.after.is_empty()
    }
}

/// Only an expression.
const fn value(name: &'static str, value: &'static str) -> Rewrite {
    let_(name, "", value)
}

/// With code before it.
const fn let_(name: &'static str, before: &'static str, value: &'static str) -> Rewrite {
    Rewrite {
        name,
        items: "",
        before,
        value,
        after: "",
        only: None,
    }
}

/// With all that follows in it.
const fn rest(
    name: &'static str,
    before: &'static str,
    value: &'static str,
    after: &'static str,
) -> Rewrite {
    Rewrite {
        after,
        ..let_(name, before, value)
    }
}

const HOLDER: &str = "#[derive(Clone, Debug, PartialEq)] struct S$n { inner: $t, count: u32 }";
const SAME: &str = "fn same$n(x: $t) -> $t { x }";
const ENUM: &str = "enum E$n { Full($t), Named { inner: $t }, Empty }";
const TRAIT: &str = "trait Get$n { fn get$n(&self) -> $t; }
    struct S$n { inner: $t }
    impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } }";
const WRAP: &str = "#[derive(Clone, Debug)] struct W$n($t);";

pub const REWRITES: &[Rewrite] = &[
    // Names and blocks.
    let_("let", "let a$n = $e;", "a$n"),
    let_("let with a type", "let a$n: $t = $e;", "a$n"),
    let_("let later", "let a$n; a$n = $e;", "a$n"),
    let_("shadowing", "let a$n = $e; let a$n = a$n;", "a$n"),
    let_("shadowing in a block", "let a$n = $e; { let a$n = 1; drop(a$n); }", "a$n"),
    value("block", "{ $e }"),
    value("block with a let", "{ let b$n = $e; b$n }"),
    let_("block around all", "let a$n = { $s $e };", "a$n"),
    let_("unsafe block", "let a$n = unsafe { $e };", "a$n"),
    let_("reference", "let a$n = $e; let b$n = &a$n;", "b$n.clone()"),
    let_("two references", "let a$n = $e; let b$n = &&a$n;", "(**b$n).clone()"),
    let_("let ref", "let ref a$n = $e;", "a$n.clone()"),
    let_("replaced by itself", "let mut a$n = <$t>::default(); a$n = $e;", "a$n"),
    let_("written through a reference", "let mut a$n = <$t>::default(); let b$n = &mut a$n; *b$n = $e;", "a$n"),
    let_("returned early", r#"let a$n = $e; if chance() { return Err("none".into()); }"#, "a$n"),
    // Decisions.
    let_("if", "let a$n = $e;", "if chance() { a$n.clone() } else { a$n }"),
    let_("if with a let", "let a$n = $e; let b$n; if chance() { b$n = a$n.clone(); } else { b$n = a$n; }", "b$n"),
    let_("match on a bool", "let a$n = $e;", "match chance() { true => a$n.clone(), false => a$n }"),
    value("match", "match ($e) { x$n => x$n }"),
    value("match with a guard", "match ($e) { x$n if chance() => x$n, x$n => x$n }"),
    value("match with @", "match ($e) { x$n @ _ => x$n }"),
    value("match on a tuple", "match ($e, 1) { (x$n, 1) => x$n, (x$n, _) => x$n }"),
    value("match on an option", "match Some($e) { Some(x$n) => x$n, None => Default::default() }"),
    let_("match on a reference", "let a$n = Some($e);", "match &a$n { Some(x$n) => x$n.clone(), None => Default::default() }"),
    value("match with a way out", r#"match Some($e) { Some(x$n) => x$n, None => return Err("none".into()) }"#),
    value("match on a result", "match Ok::<$t, Fault>($e) { Ok(x$n) => x$n, Err(e) => return Err(e) }"),
    value("if let", "if let Some(x$n) = Some($e) { x$n } else { Default::default() }"),
    rest("if let around the rest", "if let Some(a$n) = Some($e) {", "a$n", "}"),
    rest("if let chain", "if let Some(a$n) = Some($e) && chance() {", "a$n", "}"),
    rest("if around the rest", "let a$n = $e; if chance() {", "a$n", "}"),
    rest("else around the rest", r#"let a$n = $e; if chance() { return Err("none".into()); } else {"#, "a$n", "}"),
    rest("match around the rest", "match Some($e) { None => {} Some(a$n) => {", "a$n", "} }"),
    let_("let else", r#"let Some(a$n) = Some($e) else { return Err("none".into()); };"#, "a$n"),
    let_("let else with a result", r#"let Ok(a$n) = Ok::<$t, Fault>($e) else { return Err("none".into()); };"#, "a$n"),
    let_("labeled block", "let a$n = $e; let b$n = 'b$n: { if chance() { break 'b$n a$n.clone(); } a$n };", "b$n"),
    // Tuples, structs and enums.
    value("tuple", "($e, 1).0"),
    value("nested tuple", "((1, $e), 2).0.1"),
    let_("let with a tuple", "let (a$n, _) = ($e, 1);", "a$n"),
    let_("let with a nested tuple", "let (_, (a$n, ..)) = (1, ($e, 2, 3));", "a$n"),
    let_("assigned tuple", "let a$n; let b$n; (a$n, b$n) = ($e, 1); drop(b$n);", "a$n"),
    value("field", "S$n { inner: $e, count: 1 }.inner").with(HOLDER),
    let_("field in a variable", "let a$n = S$n { inner: $e, count: 1 };", "a$n.inner").with(HOLDER),
    let_("field that is copied", "let a$n = S$n { inner: $e, count: 1 }; let b$n = a$n.clone();", "b$n.inner").with(HOLDER),
    let_("field in a pattern", "let S$n { inner: a$n, .. } = (S$n { inner: $e, count: 1 });", "a$n").with(HOLDER),
    let_("field with a short name", "let inner = $e; let S$n { inner, .. } = (S$n { inner, count: 1 });", "inner").with(HOLDER),
    let_("field that is set", "let mut a$n = S$n { inner: Default::default(), count: 1 }; a$n.inner = $e;", "a$n.inner").with(HOLDER),
    let_("struct update", "let a$n = S$n { inner: $e, count: 1 }; let b$n = S$n { count: 2, ..a$n };", "b$n.inner").with(HOLDER),
    value("field of a field", "O$n { s: S$n { inner: $e } }.s.inner")
        .with("struct S$n { inner: $t } struct O$n { s: S$n }"),
    value("generic struct", "G$n { inner: $e }.inner").with("struct G$n<T> { inner: T }"),
    value("newtype", "W$n($e).0").with(WRAP),
    let_("newtype in a pattern", "let W$n(a$n) = W$n($e);", "a$n").with(WRAP),
    let_("optional field", "let a$n = S$n { inner: Some($e) };", "a$n.inner.unwrap_or_default()")
        .with("struct S$n { inner: Option<$t> }"),
    let_("field with a reference", "let b$n = $e; let a$n = S$n { inner: &b$n };", "a$n.inner.clone()")
        .with("struct S$n<'a> { inner: &'a $t }"),
    value("enum", "match E$n::Full($e) { E$n::Full(x) | E$n::Named { inner: x } => x, E$n::Empty => Default::default() }").with(ENUM),
    value("enum with a named field", "match (E$n::Named { inner: $e }) { E$n::Named { inner } => inner, _ => Default::default() }").with(ENUM),
    value("enum with a method", "E$n::Full($e).take()").with("enum E$n { Full($t), Empty }
        impl E$n { fn take(self) -> $t { match self { Self::Full(x) => x, Self::Empty => Default::default() } } }"),
    value("enum with a method that borrows", "E$n::Full($e).get().cloned().unwrap_or_default()").with("enum E$n { Full($t), Empty }
        impl E$n { fn get(&self) -> Option<&$t> { if let E$n::Full(x) = self { Some(x) } else { None } } }"),
    // Options and results.
    value("option and ?", r#"Some($e).ok_or("none")?"#),
    value("option and ok_or_else", r#"Some($e).ok_or_else(|| format!("none"))?"#),
    value("unwrap", "Some($e).unwrap()"),
    value("expect", r#"Some($e).expect("some")"#),
    value("unwrap_or_default", "Some($e).unwrap_or_default()"),
    value("unwrap_or_else", "Some($e).unwrap_or_else(|| Default::default())"),
    value("option map", "Some($e).map(|x| x).unwrap()"),
    value("option map with a struct", "Some($e).map(|inner| S$n { inner, count: 1 }).unwrap().inner").with(HOLDER),
    value("option map with a function", "Some($e).map(same$n).unwrap()").with(SAME),
    value("option map with a case", "Some($e).map(W$n).unwrap().0").with(WRAP),
    value("map_or", "Some($e).map_or(Default::default(), |x| x)"),
    value("map_or_else", "Some($e).map_or_else(|| Default::default(), |x| x)"),
    value("and_then", "Some($e).and_then(|x| Some(x)).unwrap()"),
    value("option filter", "Some($e).filter(|_| chance()).unwrap_or_default()"),
    value("option or", "None.or(Some($e)).unwrap()"),
    let_("option or_else", "let a$n = $e;", "None.or_else(|| Some(a$n)).unwrap()"),
    value("option zip", "Some($e).zip(Some(1)).unwrap().0"),
    value("option xor", "Some($e).xor(None).unwrap()"),
    let_("option as_ref", "let a$n = Some($e);", "a$n.as_ref().unwrap().clone()"),
    let_("option as_mut", "let mut a$n = Some(<$t>::default()); if let Some(x) = a$n.as_mut() { *x = $e; }", "a$n.unwrap()"),
    let_("option take", "let mut a$n = Some($e);", "a$n.take().unwrap()"),
    let_("option replace", "let mut a$n = None; a$n.replace($e);", "a$n.unwrap()"),
    let_("option insert", "let mut a$n = None; a$n.insert($e);", "a$n.unwrap()"),
    let_("option get_or_insert_with", "let mut a$n = None; let b$n = $e; a$n.get_or_insert_with(|| b$n);", "a$n.unwrap()"),
    value("option flatten", "Some(Some($e)).flatten().unwrap()"),
    value("option iter", "Some($e).into_iter().next().unwrap()"),
    let_("then", "let a$n = $e;", "chance().then(|| a$n).unwrap_or_default()"),
    value("result and ?", "Ok::<$t, Fault>($e)?"),
    value("result ok", "Ok::<$t, Fault>($e).ok().unwrap()"),
    value("map_err", r#"Ok::<$t, u32>($e).map_err(|e| format!("bad {e}"))?"#),
    value("result map", "Ok::<$t, Fault>($e).map(|x| x)?"),
    value("result and_then", "Ok::<$t, Fault>($e).and_then(|x| Ok(x))?"),
    value("result unwrap_or_else", "Ok::<$t, Fault>($e).unwrap_or_else(|_| Default::default())"),
    value("transpose", "Some(Ok::<$t, Fault>($e)).transpose()?.unwrap()"),
    // Functions.
    value("function", "same$n($e)").with(SAME),
    value("function with a return", "same$n($e)").with("fn same$n(x: $t) -> $t { return x; }"),
    value("function that borrows", "same$n(&$e).clone()").with("fn same$n(x: &$t) -> &$t { x }"),
    value("function that copies", "same$n(&$e)").with("fn same$n(x: &$t) -> $t { x.clone() }"),
    value("function with a pattern", "same$n(($e, 1))").with("fn same$n((x, _): ($t, u32)) -> $t { x }"),
    value("function with two inputs", "second$n(1, $e)").with("fn second$n(_: u32, x: $t) -> $t { x }"),
    value("function with a result", "ask$n($e)?").with("fn ask$n(x: $t) -> Result<$t, Fault> { Ok(x) }"),
    value("function with ? in it", "ask$n(Some($e))?")
        .with(r#"fn ask$n(x: Option<$t>) -> Result<$t, Fault> { let x = x.ok_or("none")?; Ok(x) }"#),
    value("function with an option", "ask$n($e).unwrap()").with("fn ask$n(x: $t) -> Option<$t> { let y = Some(x)?; Some(y) }"),
    value("function with a tuple", "both$n($e).1").with("fn both$n(x: $t) -> (u32, $t) { (1, x) }"),
    value("function in a function", "outer$n($e)").with("fn outer$n(x: $t) -> $t { fn inner(x: $t) -> $t { x } inner(x) }"),
    value("function that calls another", "outer$n($e)").with("fn outer$n(x: $t) -> $t { inner$n(x) } fn inner$n(x: $t) -> $t { x }"),
    value("async function", "later$n($e).await").with("async fn later$n(x: $t) -> $t { x }"),
    value("async function with a result", "later$n($e).await?").with("async fn later$n(x: $t) -> Result<$t, Fault> { Ok(x) }"),
    value("function with a future", "later$n($e).await").with("fn later$n(x: $t) -> impl Future<Output = $t> { async move { x } }"),
    value("function with a boxed future", "later$n($e).await")
        .with("fn later$n(x: $t) -> std::pin::Pin<Box<dyn Future<Output = $t> + Send>> { Box::pin(async move { x }) }"),
    value("generic function", "same$n($e)").with("fn same$n<T>(x: T) -> T { x }"),
    value("generic function with a type", "same$n::<$t>($e)").with("fn same$n<T: Clone>(x: T) -> T { x.clone() }"),
    value("generic function with where", "same$n($e)").with("fn same$n<T>(x: T) -> $t where T: Into<$t> { x.into() }"),
    value("impl Into", "same$n($e)").with("fn same$n(x: impl Into<$t>) -> $t { x.into() }"),
    value("impl trait", "ask$n(S$n { inner: $e })")
        .with("trait Get$n { fn get$n(&self) -> $t; } struct S$n { inner: $t }
            impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } }
            fn ask$n(x: impl Get$n) -> $t { x.get$n() }"),
    value("function gives an impl trait", "make$n($e).get$n()")
        .with("trait Get$n { fn get$n(&self) -> $t; } struct S$n { inner: $t }
            impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } }
            fn make$n(inner: $t) -> impl Get$n { S$n { inner } }"),
    value("const generic function", "first$n([$e])").with("fn first$n<const N: usize>(x: [$t; N]) -> $t { x[0].clone() }"),
    value("const generic struct", "S$n::<1> { all: [$e] }.first()").with("struct S$n<const N: usize> { all: [$t; N] }
        impl<const N: usize> S$n<N> { fn first(&self) -> $t { self.all[0].clone() } }"),
    value("recursion", "again$n($e, 3)").with("fn again$n(x: $t, left: u32) -> $t { if left == 0 { x } else { again$n(x, left - 1) } }"),
    value("functions that call each other", "odd$n($e, 3)")
        .with("fn odd$n(x: $t, left: u32) -> $t { if left == 0 { return x; } even$n(x, left - 1) }
            fn even$n(x: $t, left: u32) -> $t { if left == 0 { return x; } odd$n(x, left - 1) }"),
    let_("out parameter", "let mut a$n = <$t>::default(); fill$n($e, &mut a$n);", "a$n")
        .with("fn fill$n(x: $t, out: &mut $t) { *out = x; }"),
    let_("out parameter with a list", "let mut a$n = Vec::new(); fill$n($e, &mut a$n);", "a$n.remove(0)")
        .with("fn fill$n(x: $t, out: &mut Vec<$t>) { out.push(x); }"),
    let_("out parameter with a struct", "let mut a$n = S$n { inner: Default::default(), count: 1 }; fill$n($e, &mut a$n);", "a$n.inner")
        .with("struct S$n { inner: $t, count: u32 } fn fill$n(x: $t, out: &mut S$n) { out.inner = x; out.count += 1; }"),
    let_("function around all", "let a$n = all$n(p.clone())?;", "a$n")
        .with("fn all$n(p: Params) -> Result<$t, Fault> { $s Ok($e) }"),
    rest("rest in a function", "return rest$n($e).await; $c async fn rest$n(a$n: $t) -> Result<(), Fault> {", "a$n", "Ok(()) }"),
    rest("rest in a method", "return S$n { inner: $e }.rest$n().await; $c
        struct S$n { inner: $t } impl S$n { async fn rest$n(self) -> Result<(), Fault> {", "self.inner.clone()", "Ok(()) } }"),
    // Methods and traits.
    value("method", "S$n { inner: $e }.take()").with("struct S$n { inner: $t } impl S$n { fn take(self) -> $t { self.inner } }"),
    value("getter", "S$n { inner: $e }.inner().clone()").with("struct S$n { inner: $t } impl S$n { fn inner(&self) -> &$t { &self.inner } }"),
    let_("setter", "let mut a$n = S$n::default(); a$n.set_inner($e);", "a$n.inner")
        .with("#[derive(Default)] struct S$n { inner: $t } impl S$n { fn set_inner(&mut self, x: $t) { self.inner = x; } }"),
    let_("method that gives a reference to change", "let mut a$n = S$n::default(); *a$n.inner_mut() = $e;", "a$n.inner")
        .with("#[derive(Default)] struct S$n { inner: $t } impl S$n { fn inner_mut(&mut self) -> &mut $t { &mut self.inner } }"),
    value("associated function", "S$n::new($e).inner").with("struct S$n { inner: $t } impl S$n { fn new(inner: $t) -> Self { Self { inner } } }"),
    value("Self in a method", "S$n { inner: $e }.done()").with("struct S$n { inner: $t }
        impl S$n { fn pass(x: $t) -> $t { x } fn done(self) -> $t { Self::pass(self.inner) } }"),
    value("method with its full name", "S$n::take(S$n { inner: $e })").with("struct S$n { inner: $t } impl S$n { fn take(self) -> $t { self.inner } }"),
    value("method that calls another", "S$n { inner: $e }.outer()").with("struct S$n { inner: $t }
        impl S$n { fn outer(&self) -> $t { self.inner() } fn inner(&self) -> $t { self.inner.clone() } }"),
    value("trait method", "S$n { inner: $e }.get$n()").with(TRAIT),
    value("trait method for another type", "$e.pass$n()").with("trait Pass$n { fn pass$n(self) -> Self; } impl Pass$n for $t { fn pass$n(self) -> Self { self } }"),
    value("trait method for all types", "$e.pass$n()")
        .with("trait Pass$n: Sized { fn pass$n(self) -> Self; } impl<T: Clone> Pass$n for T { fn pass$n(self) -> Self { self } }"),
    value("trait method that is there already", "S$n { inner: $e }.both$n()").with("trait Get$n { fn get$n(&self) -> $t; fn both$n(&self) -> $t { self.get$n() } }
        struct S$n { inner: $t } impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } }"),
    value("trait method with its full name", "<S$n as Get$n>::get$n(&S$n { inner: $e })").with(TRAIT),
    value("generic trait", "S$n { inner: $e }.get$n()").with("trait Get$n<T> { fn get$n(&self) -> T; }
        struct S$n { inner: $t } impl Get$n<$t> for S$n { fn get$n(&self) -> $t { self.inner.clone() } }"),
    value("trait with a type in it", "S$n { inner: $e }.get$n()").with("trait Get$n { type Out; fn get$n(self) -> Self::Out; }
        struct S$n { inner: $t } impl Get$n for S$n { type Out = $t; fn get$n(self) -> Self::Out { self.inner } }"),
    let_("dyn trait in a box", "let a$n: Box<dyn Get$n> = Box::new(S$n { inner: $e });", "a$n.get$n()").with(TRAIT),
    let_("dyn trait in an Arc", "let a$n: Arc<dyn Get$n> = Arc::new(S$n { inner: $e });", "a$n.get$n()").with(TRAIT),
    let_("dyn trait behind a reference", "let b$n = S$n { inner: $e }; let a$n: &dyn Get$n = &b$n;", "a$n.get$n()").with(TRAIT),
    let_("list of dyn traits", "let a$n: Vec<Box<dyn Get$n>> = vec![Box::new(S$n { inner: $e })];", "a$n[0].get$n()").with(TRAIT),
    value("function with a dyn trait", "ask$n(&S$n { inner: $e })").with("trait Get$n { fn get$n(&self) -> $t; } struct S$n { inner: $t }
        impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } } fn ask$n(x: &dyn Get$n) -> $t { x.get$n() }"),
    value("function with a generic trait", "ask$n(&S$n { inner: $e })").with("trait Get$n { fn get$n(&self) -> $t; } struct S$n { inner: $t }
        impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } } fn ask$n<G: Get$n>(x: &G) -> $t { x.get$n() }"),
    value("struct with a dyn trait", "H$n { get: Box::new(S$n { inner: $e }) }.ask()").with("trait Get$n { fn get$n(&self) -> $t; } struct S$n { inner: $t }
        impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } }
        struct H$n { get: Box<dyn Get$n> } impl H$n { fn ask(&self) -> $t { self.get.get$n() } }"),
    value("generic struct with a trait", "H$n { get: S$n { inner: $e } }.ask()").with("trait Get$n { fn get$n(&self) -> $t; } struct S$n { inner: $t }
        impl Get$n for S$n { fn get$n(&self) -> $t { self.inner.clone() } }
        struct H$n<G> { get: G } impl<G: Get$n> H$n<G> { fn ask(&self) -> $t { self.get.get$n() } }"),
    value("builder", "Build$n::new().inner($e).count(1).build()").with("#[derive(Default)] struct Build$n { inner: Option<$t>, count: u32 }
        impl Build$n { fn new() -> Self { Self::default() }
            fn inner(mut self, x: $t) -> Self { self.inner = Some(x); self }
            fn count(self, count: u32) -> Self { Self { count, ..self } }
            fn build(self) -> $t { self.inner.unwrap_or_default() } }"),
    let_("builder that changes in place", "let mut b$n = Build$n::default(); b$n.inner($e).count(1);", "b$n.build()").with("#[derive(Default)] struct Build$n { inner: $t, count: u32 }
        impl Build$n { fn inner(&mut self, x: $t) -> &mut Self { self.inner = x; self }
            fn count(&mut self, count: u32) -> &mut Self { self.count = count; self }
            fn build(&self) -> $t { self.inner.clone() } }"),
    value("From", "S$n::from($e).inner").with("struct S$n { inner: $t } impl From<$t> for S$n { fn from(inner: $t) -> Self { Self { inner } } }"),
    let_("Into", "let a$n: S$n = $e.into();", "a$n.inner").with("struct S$n { inner: $t } impl From<$t> for S$n { fn from(inner: $t) -> Self { S$n { inner } } }"),
    let_("From back again", "let a$n = <$t>::from(S$n { inner: $e });", "a$n").with("struct S$n { inner: $t } impl From<S$n> for $t { fn from(s: S$n) -> $t { s.inner } }"),
    value("TryFrom", "S$n::try_from($e)?.inner")
        .with("struct S$n { inner: $t } impl TryFrom<$t> for S$n { type Error = Fault; fn try_from(inner: $t) -> Result<Self, Fault> { Ok(Self { inner }) } }"),
    let_("TryInto", "let a$n: S$n = $e.try_into()?;", "a$n.inner")
        .with("struct S$n { inner: $t } impl TryFrom<$t> for S$n { type Error = Fault; fn try_from(inner: $t) -> Result<Self, Fault> { Ok(Self { inner }) } }"),
    value("Deref", "(*W$n($e)).clone()").with("struct W$n($t); impl Deref for W$n { type Target = $t; fn deref(&self) -> &$t { &self.0 } }"),
    let_("Deref by itself", "let a$n = W$n($e); let b$n: &$t = &a$n;", "b$n.clone()").with("struct W$n($t); impl Deref for W$n { type Target = $t; fn deref(&self) -> &$t { &self.0 } }"),
    value("own AsRef", "S$n { inner: $e }.as_ref().clone()").with("struct S$n { inner: $t } impl AsRef<$t> for S$n { fn as_ref(&self) -> &$t { &self.inner } }"),
    value("another module", "wrap$n::deep::same($e)").with("mod wrap$n { pub mod deep { use super::super::*; pub fn same(x: $t) -> $t { x } } }"),
    value("use with another name", "other$n($e)").with("mod wrap$n { use super::*; pub fn same(x: $t) -> $t { x } } use wrap$n::same as other$n;"),
    value("pub use with another name", "wrap$n::other($e)")
        .with("mod wrap$n { mod deep { use super::super::*; pub fn same(x: $t) -> $t { x } } pub use deep::same as other; }"),
    value("type alias", "same$n($e)").with("type Al$n = $t; fn same$n(x: Al$n) -> Al$n { x }"),
    value("alias of a struct", "Al$n { inner: $e }.take()").with("struct S$n { inner: $t } impl S$n { fn take(self) -> $t { self.inner } } type Al$n = S$n;"),
    // Closures.
    value("closure that is called at once", "(|x: $t| x)($e)"),
    let_("closure without inputs", "let a$n = $e;", "(move || a$n)()"),
    let_("closure in a variable", "let c$n = |x: $t| x;", "c$n($e)"),
    let_("closure that keeps it", "let a$n = $e; let c$n = move || a$n.clone();", "c$n()"),
    let_("closure around all", "let a$n = (|| -> Result<$t, Fault> { $s Ok($e) })()?;", "a$n"),
    let_("closure that writes", "let mut a$n = <$t>::default(); let mut c$n = |x: $t| a$n = x; c$n($e);", "a$n"),
    value("closure that is passed on", "run$n(|x| x, $e)").with("fn run$n(f: impl Fn($t) -> $t, x: $t) -> $t { f(x) }"),
    let_("closure with data that is passed on", "let a$n = $e;", "run$n(move || a$n)").with("fn run$n(f: impl FnOnce() -> $t) -> $t { f() }"),
    let_("closure that is passed on and writes", "let mut a$n = <$t>::default(); run$n($e, |x| a$n = x);", "a$n")
        .with("fn run$n(x: $t, mut f: impl FnMut($t)) { f(x) }"),
    value("closure behind dyn", "run$n(&|x| x, $e)").with("fn run$n(f: &dyn Fn($t) -> $t, x: $t) -> $t { f(x) }"),
    let_("closure in a box", "let c$n: Box<dyn Fn($t) -> $t> = Box::new(|x| x);", "c$n($e)"),
    value("closure in a field", "(S$n { run: Box::new(|x| x) }.run)($e)").with("struct S$n { run: Box<dyn Fn($t) -> $t> }"),
    value("function that makes a closure", "make$n($e)()").with("fn make$n(x: $t) -> impl Fn() -> $t { move || x.clone() }"),
    value("function that makes a closure with an input", "make$n()($e)").with("fn make$n() -> impl Fn($t) -> $t { |x| x }"),
    let_("function pointer", "let c$n: fn($t) -> $t = same$n;", "c$n($e)").with(SAME),
    value("function that is passed on", "run$n(same$n, $e)").with("fn same$n(x: $t) -> $t { x } fn run$n(f: fn($t) -> $t, x: $t) -> $t { f(x) }"),
    let_("function chosen by match", "let c$n = match chance() { true => same$n, false => other$n };", "c$n($e)").with("fn same$n(x: $t) -> $t { x } fn other$n(x: $t) -> $t { x }"),
    let_("async block", "let a$n = $e;", "async move { a$n }.await"),
    let_("async block around all", "let a$n = async { $s Ok::<$t, Fault>($e) }.await?;", "a$n"),
    value("async closure", "(async |x: $t| x)($e).await"),
    // Lists and iterators.
    value("array", "[$e][0].clone()"),
    value("list", "vec![$e][0].clone()"),
    let_("list with push", "let mut a$n = Vec::new(); a$n.push($e);", "a$n.pop().unwrap()"),
    let_("list with extend", "let mut a$n = Vec::new(); a$n.extend(Some($e));", "a$n.swap_remove(0)"),
    let_("list with insert", "let mut a$n = Vec::new(); a$n.insert(0, $e);", "a$n.first().cloned().unwrap()"),
    let_("element that is set", "let mut a$n = vec![<$t>::default()]; a$n[0] = $e;", "a$n[0].clone()"),
    let_("element that is changed", "let mut a$n = vec![<$t>::default()]; if let Some(x) = a$n.get_mut(0) { *x = $e; }", "a$n[0].clone()"),
    let_("list get", "let a$n = vec![$e];", "a$n.get(0).cloned().unwrap_or_default()"),
    let_("list last", "let a$n = vec![$e];", "a$n.last().unwrap().clone()"),
    let_("list drain", "let mut a$n = vec![$e];", "a$n.drain(..).next().unwrap()"),
    let_("list of tuples", "let a$n = vec![(1, $e)];", "a$n[0].1.clone()"),
    let_("list of structs", "let a$n = vec![S$n { inner: $e, count: 1 }];", "a$n[0].inner.clone()").with(HOLDER),
    let_("part of a list", "let a$n = vec![$e];", "a$n[0..1][0].clone()"),
    let_("list with split_first", r#"let a$n = vec![$e]; let Some((b$n, _)) = a$n.split_first() else { return Err("none".into()); };"#, "b$n.clone()"),
    let_("slice pattern", r#"let a$n = vec![$e]; let [b$n, ..] = a$n.as_slice() else { return Err("none".into()); };"#, "b$n.clone()"),
    let_("array pattern", "let [a$n, _] = [$e, Default::default()];", "a$n"),
    let_("queue", "let mut a$n = VecDeque::new(); a$n.push_back($e);", "a$n.pop_front().unwrap()"),
    let_("set", "let mut a$n = HashSet::new(); a$n.insert($e);", "a$n.into_iter().next().unwrap()"),
    value("iterator", "vec![$e].into_iter().next().unwrap()"),
    value("iterator once", "std::iter::once($e).next().unwrap()"),
    value("iterator map", "vec![$e].into_iter().map(|x| x).next().unwrap()"),
    value("iterator filter", "vec![$e].into_iter().filter(|_| chance()).next().unwrap_or_default()"),
    value("iterator filter_map", "vec![$e].into_iter().filter_map(|x| Some(x)).next().unwrap_or_default()"),
    value("iterator flat_map", "vec![$e].into_iter().flat_map(|x| vec![x]).next().unwrap_or_default()"),
    value("iterator collect", "vec![$e].iter().cloned().collect::<Vec<_>>().remove(0)"),
    value("iterator collect to a result", "vec![$e].into_iter().map(|x| Ok(x)).collect::<Result<Vec<$t>, Fault>>()?.remove(0)"),
    value("iterator last", "vec![$e].into_iter().last().unwrap()"),
    value("iterator nth", "vec![$e].into_iter().nth(0).unwrap()"),
    value("iterator find", "vec![$e].into_iter().find(|_| true).unwrap()"),
    value("iterator find_map", "vec![$e].into_iter().find_map(|x| Some(x)).unwrap()"),
    value("iterator rev", "vec![$e].into_iter().rev().next().unwrap()"),
    value("iterator zip", "vec![$e].into_iter().zip(vec![1]).next().unwrap().0"),
    value("iterator enumerate", "vec![$e].into_iter().enumerate().next().unwrap().1"),
    value("iterator enumerate and map", "vec![$e].into_iter().enumerate().map(|(_, x)| x).next().unwrap()"),
    value("iterator chain", "vec![<$t>::default()].into_iter().chain(Some($e)).last().unwrap()"),
    value("iterator fold", "vec![$e].into_iter().fold(<$t>::default(), |_, x| x)"),
    value("iterator reduce", "vec![$e].into_iter().reduce(|_, x| x).unwrap()"),
    value("iterator max_by_key", "vec![$e].into_iter().max_by_key(|_| 1).unwrap()"),
    value("iterator partition", "vec![$e].into_iter().partition::<Vec<_>, _>(|_| true).0.remove(0)"),
    value("iterator unzip", "vec![($e, 1)].into_iter().unzip::<_, _, Vec<_>, Vec<_>>().0.remove(0)"),
    value("iterator peekable", "vec![$e].into_iter().peekable().peek().unwrap().clone()"),
    let_("iterator for_each", "let mut a$n = <$t>::default(); vec![$e].into_iter().for_each(|x| a$n = x);", "a$n"),
    value("impl Iterator", "all$n($e).next().unwrap()").with("fn all$n(x: $t) -> impl Iterator<Item = $t> { vec![x].into_iter().map(|x| x) }"),
    value("function with an impl Iterator", "first$n(vec![$e].into_iter())").with("fn first$n(mut all: impl Iterator<Item = $t>) -> $t { all.next().unwrap_or_default() }"),
    value("own iterator", "Own$n { left: Some($e) }.next().unwrap()")
        .with("struct Own$n { left: Option<$t> } impl Iterator for Own$n { type Item = $t; fn next(&mut self) -> Option<$t> { self.left.take() } }"),
    let_("own iterator in a loop", "let mut a$n = <$t>::default(); for x in (Own$n { left: Some($e) }) { a$n = x; }", "a$n")
        .with("struct Own$n { left: Option<$t> } impl Iterator for Own$n { type Item = $t; fn next(&mut self) -> Option<$t> { self.left.take() } }"),
    let_("own FromIterator", "let a$n: Own$n = vec![$e].into_iter().collect();", "a$n.all[0].clone()")
        .with("struct Own$n { all: Vec<$t> } impl FromIterator<$t> for Own$n { fn from_iter<I: IntoIterator<Item = $t>>(all: I) -> Self { Self { all: all.into_iter().collect() } } }"),
    // Loops.
    let_("for", "let mut a$n = <$t>::default(); for x in vec![$e] { a$n = x; }", "a$n"),
    let_("for with a reference", "let mut a$n = <$t>::default(); let b$n = vec![$e]; for x in &b$n { a$n = x.clone(); }", "a$n"),
    rest("for around the rest", "for a$n in [$e] {", "a$n", "}"),
    rest("for with a number", "for (_, a$n) in vec![$e].into_iter().enumerate() {", "a$n", "}"),
    let_("loop with break", "let mut b$n = Some($e); let a$n = loop { if let Some(x) = b$n.take() { break x; } };", "a$n"),
    let_("while let", "let mut b$n = vec![$e]; let mut a$n = <$t>::default(); while let Some(x) = b$n.pop() { a$n = x; }", "a$n"),
    let_("while with a counter", "let b$n = vec![$e]; let mut a$n = <$t>::default(); let mut i$n = 0; while i$n < b$n.len() { a$n = b$n[i$n].clone(); i$n += 1; }", "a$n"),
    let_("loop with an accumulator", "let mut a$n = Vec::new(); for x in [$e] { a$n.push(x); }", "a$n.remove(0)"),
    // Maps.
    let_("map", "let mut a$n = HashMap::new(); a$n.insert(1, $e);", "a$n.remove(&1).unwrap()"),
    let_("map get", r#"let mut a$n = HashMap::new(); a$n.insert("k", $e);"#, r#"a$n.get("k").cloned().unwrap_or_default()"#),
    let_("map index", "let a$n = HashMap::from([(1, $e)]);", "a$n[&1].clone()"),
    let_("map entry", "let mut a$n = HashMap::new(); a$n.entry(1).or_insert($e);", "a$n[&1].clone()"),
    let_("map entry that is set", "let mut a$n = HashMap::new(); *a$n.entry(1).or_insert_with(<$t>::default) = $e;", "a$n[&1].clone()"),
    let_("map entry with a list", "let mut a$n: HashMap<u32, Vec<$t>> = HashMap::new(); a$n.entry(1).or_default().push($e);", "a$n[&1][0].clone()"),
    let_("map values", "let a$n = BTreeMap::from([(1, $e)]);", "a$n.values().next().unwrap().clone()"),
    let_("map keys", "let a$n = HashMap::from([($e, 1)]);", "a$n.keys().next().unwrap().clone()"),
    let_("map in a loop", "let b$n = HashMap::from([(1, $e)]); let mut a$n = <$t>::default(); for (_, x) in &b$n { a$n = x.clone(); }", "a$n"),
    let_("map with collect", "let a$n: HashMap<u32, $t> = vec![(1, $e)].into_iter().collect();", "a$n.into_values().next().unwrap()"),
    let_("map get_mut", "let mut a$n = HashMap::from([(1, <$t>::default())]); if let Some(x) = a$n.get_mut(&1) { *x = $e; }", "a$n.remove(&1).unwrap()"),
    // Pointers, cells and threads.
    value("Box", "(*Box::new($e))"),
    value("Arc", "Arc::new($e).as_ref().clone()"),
    let_("Arc clone", "let a$n = Arc::new($e); let b$n = Arc::clone(&a$n);", "(*b$n).clone()"),
    let_("Rc", "let a$n = Rc::new($e);", "Rc::try_unwrap(a$n).unwrap_or_default()"),
    let_("RefCell", "let a$n = RefCell::new($e);", "a$n.borrow().clone()"),
    let_("RefCell that is written", "let a$n = RefCell::new(<$t>::default()); *a$n.borrow_mut() = $e;", "a$n.into_inner()"),
    let_("RefCell replace", "let a$n = Rc::new(RefCell::new(<$t>::default())); a$n.replace($e);", "a$n.take()"),
    let_("Cell", "let a$n = std::cell::Cell::new(<$t>::default()); a$n.set($e);", "a$n.take()"),
    let_("Mutex", "let a$n = Mutex::new($e);", "a$n.lock().unwrap().clone()"),
    let_("Mutex that is written", "let a$n = Arc::new(Mutex::new(<$t>::default())); *a$n.lock().unwrap() = $e;", "a$n.lock().unwrap().clone()"),
    let_("Mutex with a list", "let a$n = Mutex::new(Vec::new()); a$n.lock().unwrap().push($e);", "a$n.into_inner().unwrap().remove(0)"),
    let_("Mutex with a guard", "let a$n = Mutex::new(<$t>::default()); { let mut b$n = a$n.lock().unwrap(); *b$n = $e; }", "a$n.into_inner().unwrap()"),
    let_("RwLock", "let a$n = RwLock::new(<$t>::default()); *a$n.write().unwrap() = $e;", "a$n.read().unwrap().clone()"),
    let_("OnceLock", "let a$n = OnceLock::new(); let b$n = $e; a$n.get_or_init(|| b$n);", "a$n.get().unwrap().clone()"),
    let_("OnceLock set", "let a$n = OnceLock::new(); let _ = a$n.set($e);", "a$n.into_inner().unwrap()"),
    let_("LazyLock", "let b$n = $e; let a$n = std::sync::LazyLock::new(move || b$n);", "a$n.clone()"),
    let_("Cow owned", "let a$n: Cow<$t> = Cow::Owned($e);", "a$n.into_owned()"),
    let_("Cow borrowed", "let b$n = $e; let a$n = Cow::Borrowed(&b$n);", "a$n.into_owned()"),
    let_("mem take", "let mut a$n = $e;", "std::mem::take(&mut a$n)"),
    let_("mem replace", "let mut a$n = $e;", "std::mem::replace(&mut a$n, Default::default())"),
    let_("mem replace that writes", "let mut a$n = <$t>::default(); drop(std::mem::replace(&mut a$n, $e));", "a$n"),
    let_("mem swap", "let mut a$n = $e; let mut b$n = <$t>::default(); std::mem::swap(&mut a$n, &mut b$n);", "b$n"),
    let_("channel", "let (to$n, from$n) = mpsc::channel(); to$n.send($e).unwrap();", "from$n.recv().unwrap()"),
    let_("channel in a loop", "let (to$n, from$n) = mpsc::channel(); to$n.send($e).unwrap(); drop(to$n); let mut a$n = <$t>::default(); for x in from$n { a$n = x; }", "a$n"),
    let_("async channel", "let (to$n, mut from$n) = tokio::sync::mpsc::channel(1); to$n.send($e).await?;", "from$n.recv().await.unwrap()"),
    let_("oneshot", "let (to$n, from$n) = tokio::sync::oneshot::channel(); let _ = to$n.send($e);", "from$n.await?"),
    let_("spawn", "let a$n = $e;", "tokio::spawn(async move { a$n }).await?"),
    let_("spawn with a channel", "let a$n = $e; let (to$n, mut from$n) = tokio::sync::mpsc::channel(1); tokio::spawn(async move { let _ = to$n.send(a$n).await; });", "from$n.recv().await.unwrap()"),
    let_("spawn_blocking", "let a$n = $e;", "tokio::task::spawn_blocking(move || a$n).await?"),
    let_("thread", "let a$n = $e;", "std::thread::spawn(move || a$n).join().unwrap()"),
    let_("thread scope", "let a$n = $e; let b$n = std::thread::scope(|s| s.spawn(|| a$n.clone()).join().unwrap());", "b$n"),
    rest("spawn around the rest", "let a$n = $e; tokio::spawn(async move {", "a$n", "Ok::<(), Fault>(()) }).await??;"),
    // Macros.
    value("macro", "same$n!($e)").with("macro_rules! same$n { ($x:expr) => { $x }; }"),
    value("macro with a block", "same$n!($e)").with("macro_rules! same$n { ($x:expr) => {{ let y = $x; y }}; }"),
    let_("macro with a let", "keep$n!(a$n, $e);", "a$n").with("macro_rules! keep$n { ($x:ident, $y:expr) => { let $x = $y; }; }"),
    value("macro with ?", "ask$n!(Some($e))").with(r#"macro_rules! ask$n { ($x:expr) => { match $x { Some(x) => x, None => return Err("none".into()) } }; }"#),
    value("macro that calls a function", "call$n!($e)").with("fn same$n(x: $t) -> $t { x } macro_rules! call$n { ($x:expr) => { same$n($x) }; }"),
    value("macro that makes a function", "made$n($e)").with("macro_rules! make$n { ($x:ident) => { fn $x(x: $t) -> $t { x } }; } make$n!(made$n);"),
    value("macro with a list", "all$n![$e].remove(0)").with("macro_rules! all$n { ($($x:expr),*) => { vec![$($x),*] }; }"),
    // Only for a text.
    value("format", r#"format!("a {}", $e)"#).text(),
    let_("format with a name", "let a$n = $e;", r#"format!("a {a$n} b")"#).text(),
    value("format with a name for it", r#"format!("{x:>5}", x = $e)"#).text(),
    value("to_string", "$e.to_string()").text(),
    value("to_owned", "$e.as_str().to_owned()").text(),
    value("String::from", "String::from($e.as_str())").text(),
    value("trim", "$e.trim().to_string()").text(),
    value("part of a text", "$e[..].to_string()").text(),
    value("plus", r#"(String::from("a ") + &$e)"#).text(),
    let_("+=", "let mut a$n = String::new(); a$n += &$e;", "a$n").text(),
    let_("push_str", "let mut a$n = String::new(); a$n.push_str(&$e);", "a$n").text(),
    let_("write", "use std::fmt::Write as _; let mut a$n = String::new(); write!(a$n, \"{}\", $e)?;", "a$n").text(),
    let_("writeln to bytes", "use std::io::Write as _; let mut a$n = Vec::new(); writeln!(&mut a$n, \"{}\", $e)?;", "String::from_utf8(a$n)?").text(),
    value("concat", r#"["a", &$e].concat()"#).text(),
    value("join", r#"[$e, String::from("a")].join(" ")"#).text(),
    value("letters", "$e.chars().collect::<String>()").text(),
    let_("letters in a loop", "let mut a$n = String::new(); for c in $e.chars() { a$n.push(c); }", "a$n").text(),
    value("bytes", "String::from_utf8($e.into_bytes())?").text(),
    value("bytes that may be wrong", "String::from_utf8_lossy($e.as_bytes()).into_owned()").text(),
    value("split", r#"$e.split(',').map(|x| x.trim()).collect::<Vec<_>>().join(",")"#).text(),
    value("lines with a map", r#"$e.lines().map(|x| format!("{x} ")).collect::<String>()"#).text(),
    value("text fold", "$e.split(' ').fold(String::new(), |all, x| all + x)").text(),
    let_("split_once", r#"let a$n = format!("k={}", $e); let Some((_, b$n)) = a$n.split_once('=') else { return Err("none".into()); };"#, "b$n.to_string()").text(),
    let_("strip_prefix", "let a$n = $e;", "a$n.strip_prefix(\"a\").unwrap_or(&a$n).to_string()").text(),
    value("lower case", "$e.to_lowercase()").text(),
    value("Box<str>", "$e.into_boxed_str().into_string()").text(),
    let_("Arc<str>", "let a$n: Arc<str> = Arc::from($e);", "a$n.to_string()").text(),
    value("parse to a text", "$e.parse::<String>()?").text(),
    value("Cow<str>", "Cow::from($e).into_owned()").text(),
    value("function with a Cow", "tidy$n(&$e).into_owned()")
        .with(r#"fn tidy$n(x: &str) -> Cow<'_, str> { if x.is_empty() { Cow::Borrowed(x) } else { Cow::Owned(format!("{x} ")) } }"#).text(),
    value("AsRef<str>", "own$n($e)").with("fn own$n(x: impl AsRef<str>) -> String { x.as_ref().to_owned() }").text(),
    value("function with a str", "own$n(&$e)").with("fn own$n(x: &str) -> String { x.to_owned() }").text(),
    value("function with a life time", "own$n(&$e).to_string()").with("fn own$n<'a>(x: &'a str) -> &'a str { x }").text(),
    value("own Display", "S$n($e).to_string()")
        .with(r#"struct S$n(String); impl fmt::Display for S$n { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}", self.0) } }"#).text(),
    value("own Display in a text", r#"format!("{}", S$n { x: $e })"#)
        .with(r#"struct S$n { x: String } impl fmt::Display for S$n { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str(&self.x) } }"#).text(),
    value("Display that calls another", "S$n($e).to_string()")
        .with(r#"struct S$n(String); impl fmt::Display for S$n { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) } }"#).text(),
    value("function with a Display", "show$n(&$e)").with("fn show$n(x: &dyn fmt::Display) -> String { x.to_string() }").text(),
    value("own Debug", r#"format!("{:?}", S$n($e))"#)
        .with(r#"struct S$n(String); impl fmt::Debug for S$n { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_tuple("S").field(&self.0).finish() } }"#).text(),
    value("own FromStr", "$e.parse::<S$n>()?.0")
        .with("struct S$n(String); impl FromStr for S$n { type Err = Fault; fn from_str(x: &str) -> Result<Self, Fault> { Ok(S$n(x.to_owned())) } }").text(),
    value("own From<&str>", "S$n::from($e.as_str()).0").with("struct S$n(String); impl From<&str> for S$n { fn from(x: &str) -> Self { Self(x.to_owned()) } }").text(),
    value("own Add", "(S$n($e) + S$n(String::new())).0")
        .with("struct S$n(String); impl std::ops::Add for S$n { type Output = S$n; fn add(self, other: S$n) -> S$n { S$n(self.0 + &other.0) } }").text(),
    let_("own Extend", "let mut a$n = String::new(); a$n.extend([$e]);", "a$n").text(),
    let_("own Write", "use std::fmt::Write as _; let mut a$n = S$n::default(); write!(a$n, \"{}\", $e)?;", "a$n.0")
        .with("#[derive(Default)] struct S$n(String); impl fmt::Write for S$n { fn write_str(&mut self, x: &str) -> fmt::Result { self.0.push_str(x); Ok(()) } }").text(),
    let_("path", "let a$n = std::path::PathBuf::from($e);", "a$n.display().to_string()").text(),
];
