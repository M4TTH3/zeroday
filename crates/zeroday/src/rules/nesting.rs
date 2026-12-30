use std::collections::{HashMap, HashSet};

use zeroday_sdk::{Code, Example, Findings, Kind, NodeId, Plugin, ProjectCx, Route};

/// Reports a parser or decoder that calls itself while it reads, such as once for each open
/// bracket, if nothing limits how deep that goes. A small file with 100,000 brackets then
/// uses up the stack. Rust ends the whole program when that happens, and nothing can catch
/// it.
///
/// To fix it, count how deep you are, and return an error if it is too much. serde_json
/// stops at 128, for example. Or let the stack grow with `stacker::maybe_grow`.
///
/// It knows a parser by its types and names, such as a `&mut Parser`, a `Cursor`,
/// `parse(tokens, &mut pos)` or `parse_value(text: &str)`. A serde format of your own counts
/// too. Walking a tree that is already in memory, or a folder, does not.
///
/// It cannot see every circle. In `x.value()` nobody may have written down what `x` is, and
/// in `T::decode(reader)` or `text.parse::<T>()` we do not follow the trait. If a parser
/// compares something called `depth`, it counts as limited, whatever that is for. It also
/// reports parsers that only read what you type yourself, because the code does not say who
/// writes the input.
pub struct EndlessNesting;

const MESSAGE: &str = "this parser calls itself while it reads its input, and nothing limits how \
                       deep that goes. A small input can use up the stack, which ends the \
                       whole program. Count how deep it is, and return an error at some point";

const LIMITED: &str = "Does `function` limit how many levels deep `matched` can go, for example \
                       with a counter that it compares with a maximum before it calls itself \
                       again? A limit on the length of the input, or on how many items a list \
                       has, does not count. Neither does a counter that starts again at 0 on \
                       the way, or one that stands for something else, such as which operator \
                       comes first.";

/// The last word in the name of a type that gives its input piece by piece.
const READERS: &[&str] = &[
    "Cursor",
    "Decoder",
    "Deserializer",
    "Lexer",
    "Parser",
    "Reader",
    "Scanner",
    "Tokenizer",
];

/// The same, but these are the whole name. Most are from std, bytes, nom and winnow.
const EXACT_READERS: &[&str] = &[
    "AsyncBufRead",
    "AsyncRead",
    "Buf",
    "BufRead",
    "Bytes",
    "BytesMut",
    "CharIndices",
    "Chars",
    "File",
    "Input",
    "LocatingSlice",
    "OwnedReadHalf",
    "Peekable",
    "Read",
    "ReadHalf",
    "TcpStream",
    "Tokens",
    "UnixStream",
];

/// These too, but only as `&mut Iter`. Without that, it is often a list of results.
const ITERATORS: &[&str] = &[
    "IntoIter",
    "Iter",
    "Iterator",
    "SplitAsciiWhitespace",
    "SplitWhitespace",
    "VecDeque",
];

/// What a function of nom or winnow gives back.
const PARSER_RESULTS: &[&str] = &["IResult", "ModalResult", "PResult"];

/// Words in the name of a function that turns text or bytes into something.
const PARSES: &[&str] = &[
    "decode",
    "deserialize",
    "from",
    "lex",
    "parse",
    "parser",
    "read",
    "tokenize",
    "unmarshal",
    "unpack",
];

/// Words in the name of an iterator over what a parser reads.
const INPUTS: &[&str] = &[
    "bytes", "chars", "input", "lexer", "lines", "source", "src", "stream", "text", "token",
    "tokens", "words",
];

/// Words in the name of an input that says where something is, and is not parsed itself.
const PLACES: &[&str] = &["dir", "file", "key", "name", "path", "url"];

/// The first word of a method that takes the next piece of the input.
const TAKES: &[&str] = &[
    "accept", "advance", "bump", "chunk", "consume", "copy", "decode", "eat", "expect", "fill",
    "lex", "match", "next", "parse", "peek", "pop", "read", "scan", "seek", "shift", "skip",
    "take", "try",
];

/// Words in the name of a field or input that says how far a parser is.
const POSITIONS: &[&str] = &["cursor", "i", "idx", "index", "offset", "pos", "position"];

/// Words in the name of a value that says how deep a parser is. A `level` is not here, since
/// it often says which operators come first, and that starts again in each bracket.
const DEPTHS: &[&str] = &["budget", "depth", "fuel", "nesting", "recurse", "recursion"];

/// These make the stack grow, or do not need it.
const GROWS_STACK: &[&str] = &[
    "ensure_sufficient_stack",
    "reblessive::Stk::enter_run",
    "reblessive::Stk::enter_scope",
    "reblessive::tree::Stk::enter_run",
    "reblessive::tree::Stk::enter_scope",
    "serde_stacker::Deserializer::new",
    "stacker::grow",
    "stacker::maybe_grow",
    "stacker::remaining_stack",
];

/// Code for the question where nothing limits how deep it goes.
const BUGS: &[&str] = &[
    // It only looks at the depth at the end of the input.
    r#"
impl Parser<'_> {
    fn block(&mut self, depth: usize) -> Result<Vec<Item>, Error> {
        let mut items = Vec::new();
        loop {
            match self.next_token()? {
                Token::Open => items.push(Item::Block(self.block(depth + 1)?)),
                Token::Close => return Ok(items),
                Token::End if depth > 0 => return Err(Error::NotClosed),
                Token::End => return Ok(items),
                Token::Word(word) => items.push(Item::Word(word)),
            }
        }
    }
}"#,
    // The level says which operators come first, and starts at 0 again in each bracket.
    r#"
fn binary(tokens: &[Token], pos: &mut usize, level: usize) -> Result<Expr, Error> {
    if level == OPERATORS.len() {
        return single(tokens, pos);
    }
    let mut left = binary(tokens, pos, level + 1)?;
    while OPERATORS[level].contains(&tokens[*pos]) {
        *pos += 1;
        left = Expr::Two(Box::new(left), Box::new(binary(tokens, pos, level + 1)?));
    }
    Ok(left)
}

fn single(tokens: &[Token], pos: &mut usize) -> Result<Expr, Error> {
    let token = &tokens[*pos];
    *pos += 1;
    match token {
        Token::Open => binary(tokens, pos, 0),
        Token::Number(number) => Ok(Expr::Number(*number)),
        _ => Err(Error::Unexpected),
    }
}"#,
    r#"
impl Parser<'_> {
    fn value(&mut self) -> Result<Value, Error> {
        match self.next_byte()? {
            b'[' => self.list(),
            b'"' => self.string(),
            _ => Err(Error::Unexpected(self.pos)),
        }
    }

    fn list(&mut self) -> Result<Value, Error> {
        let mut items = Vec::new();
        while self.peek_byte()? != b']' {
            items.push(self.value()?);
        }
        self.pos += 1;
        Ok(Value::List(items))
    }
}"#,
    // How many items a list has says nothing about how deep it is.
    r#"
fn read_node(reader: &mut impl Read) -> io::Result<Node> {
    let count = reader.read_u16::<BigEndian>()?;
    if count > MAX_CHILDREN {
        return Err(io::Error::other("too many children"));
    }
    let children = (0..count).map(|_| read_node(reader)).collect::<io::Result<_>>()?;
    Ok(Node { children })
}"#,
    // One million brackets are still allowed.
    r#"
fn parse_group(text: &str) -> Result<Group, Error> {
    if text.len() > 1_000_000 {
        return Err(Error::TooLong);
    }
    match text.strip_prefix('(').and_then(|text| text.strip_suffix(')')) {
        Some(inside) => Ok(Group::Nested(Box::new(parse_group(inside)?))),
        None => Ok(Group::Word(text.to_owned())),
    }
}"#,
    // It counts, but never looks at the number.
    r#"
impl Decoder<'_> {
    fn item(&mut self) -> Result<Item, Error> {
        self.open += 1;
        let item = match self.read_byte()? {
            TAG => Item::Tagged(Box::new(self.item()?)),
            byte => Item::Byte(byte),
        };
        self.open -= 1;
        Ok(item)
    }
}"#,
    // Nobody checks this in a release build.
    r#"
fn skip_group(buf: &mut impl Buf, open: usize) -> Result<(), Error> {
    debug_assert!(open < 100);
    while buf.has_remaining() {
        match buf.get_u8() {
            START => skip_group(buf, open + 1)?,
            END => return Ok(()),
            _ => {}
        }
    }
    Err(Error::Incomplete)
}"#,
    r#"
fn condition(input: &str) -> IResult<&str, Condition> {
    alt((group, word)).parse(input)
}

fn group(input: &str) -> IResult<&str, Condition> {
    delimited(char('('), condition, char(')')).parse(input)
}"#,
];

/// Code with a limit that only the model can see.
const SAFE: &[&str] = &[
    r#"
fn from_bytes(bytes: &[u8], level: u8) -> Result<Item, Error> {
    if level == 32 {
        return Err(Error::TooDeep);
    }
    let (kind, rest) = bytes.split_first().ok_or(Error::Incomplete)?;
    match kind {
        0 => Ok(Item::Bytes(rest.to_vec())),
        _ => Ok(Item::Tagged(*kind, Box::new(from_bytes(rest, level + 1)?))),
    }
}"#,
    r#"
impl Parser<'_> {
    fn value(&mut self) -> Result<Value, Error> {
        match self.next_byte()? {
            b'[' => self.list(),
            b'"' => self.string(),
            _ => Err(Error::Unexpected(self.pos)),
        }
    }

    fn list(&mut self) -> Result<Value, Error> {
        if self.open_lists >= 64 {
            return Err(Error::TooDeep);
        }
        self.open_lists += 1;
        let mut items = Vec::new();
        while self.peek_byte()? != b']' {
            items.push(self.value()?);
        }
        self.open_lists -= 1;
        Ok(Value::List(items))
    }
}"#,
    r#"
fn read_node(reader: &mut impl Read, parents: usize) -> io::Result<Node> {
    if parents > MAX_PARENTS {
        return Err(io::Error::other("too many nodes in each other"));
    }
    let count = reader.read_u16::<BigEndian>()?;
    let children = (0..count).map(|_| read_node(reader, parents + 1)).collect::<io::Result<_>>()?;
    Ok(Node { children })
}"#,
    r#"
fn parse_group(text: &str, more: u8) -> Result<Group, Error> {
    match text.strip_prefix('(').and_then(|text| text.strip_suffix(')')) {
        Some(inside) => {
            let more = more.checked_sub(1).ok_or(Error::TooManyGroups)?;
            Ok(Group::Nested(Box::new(parse_group(inside, more)?)))
        }
        None => Ok(Group::Word(text.to_owned())),
    }
}"#,
    r#"
impl Decoder<'_> {
    fn item(&mut self) -> Result<Item, Error> {
        self.open.push(self.pos);
        if self.open.len() > 100 {
            return Err(Error::TooManyTags);
        }
        let item = match self.read_byte()? {
            TAG => Item::Tagged(Box::new(self.item()?)),
            byte => Item::Byte(byte),
        };
        self.open.pop();
        Ok(item)
    }
}"#,
    // A group in a group is an error.
    r#"
fn skip_group(buf: &mut impl Buf, is_inside: bool) -> Result<(), Error> {
    while buf.has_remaining() {
        match buf.get_u8() {
            START if is_inside => return Err(Error::GroupInGroup),
            START => skip_group(buf, true)?,
            END => return Ok(()),
            _ => {}
        }
    }
    Err(Error::Incomplete)
}"#,
];

impl Plugin for EndlessNesting {
    fn id(&self) -> &'static str {
        "endless-nesting"
    }

    #[expect(
        clippy::mutable_key_type,
        reason = "the hash of code is only about its place"
    )]
    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let names = &Names::new(cx);
        let functions = cx.find(|code| matches!(code.kind(), Kind::Function { .. }));
        let mut formats = HashSet::new();
        for visit in nested_visits(cx, &functions, names) {
            if formats.insert(parser(visit)) {
                out.report(visit, MESSAGE)
                    .dismiss_if_yes("limited", LIMITED);
            }
        }
        let starts = functions.into_iter();
        // One like `peek` only calls itself again after it got something to look at.
        let starts = starts.filter(|f| input(*f, names).is_some() && !f.name().starts_with("peek"));
        let mut starts: HashSet<Code> = starts.collect();
        let mut found: Vec<(String, Route, usize)> = Vec::new();
        let mut known = HashSet::new();
        let mut called = Called::new();
        // Parsers often have one large group of functions that call each other, and there
        // is one circle for each group. If that one has a limit, another may not.
        loop {
            let circles = cx.call_loops_through(|function| starts.contains(&function));
            if circles.is_empty() {
                break;
            }
            for circle in circles {
                let steps = circle.steps();
                let functions = functions_of(steps);
                starts.remove(&functions[0]);
                if !reads_on(steps, &functions, names) || is_limited(steps, names, &mut called) {
                    continue;
                }
                starts.retain(|start| !functions.contains(start));
                let is_known = functions.iter().any(|function| known.contains(function));
                known.extend(functions.iter().copied());
                let parser = parser_or_folder(functions[0]);
                match found.iter_mut().find(|(other, ..)| *other == parser) {
                    Some((_, shown, more)) => {
                        *more += usize::from(!is_known);
                        // One like `binary(level + 1)` often comes to an end, but not the
                        // longer one around it that goes through a bracket.
                        if circle.steps().len() > shown.steps().len() {
                            *shown = circle;
                        }
                    }
                    None if is_known => {}
                    None => found.push((parser, circle, 0)),
                }
            }
        }
        // One counter can fix a whole parser, so it is one issue.
        for (_, circle, more) in found {
            let message = match more {
                0 => MESSAGE.to_owned(),
                _ => format!("{MESSAGE}. The same parser has more calls like this: {more}"),
            };
            out.report_route(&circle, message)
                .dismiss_if_yes("limited", LIMITED);
        }
    }

    fn examples(&self) -> Vec<Example> {
        let bugs = BUGS.iter().map(|code| Example::bug("limited", code));
        let safe = SAFE.iter().map(|code| Example::safe("limited", code));
        bugs.chain(safe).collect()
    }
}

/// Names of types in the project that are about reading.
struct Names {
    /// Types with a reader in a field, or with how far it is.
    holders: HashSet<String>,
    /// Other names for what a function of nom or winnow gives back.
    results: HashSet<String>,
}

impl Names {
    fn new(cx: &ProjectCx) -> Self {
        let is_reader = |field: Code| match field.kind() {
            Kind::FieldDef { ty, .. } => {
                let is_it = |name: &str| is_reader_name(name) || ITERATORS.contains(&name);
                has_type_named(field.at(*ty), is_it)
            }
            _ => false,
        };
        let is_place =
            |field: Code| has_word(field.name(), POSITIONS) && field.text().ends_with("usize");
        let holders = cx.find(|code| match code.kind() {
            Kind::TypeDef { parts, .. } => {
                let mut fields = parts.iter().map(|&part| code.at(part));
                // A place alone can be about anything, such as the next free number.
                let has = |is_it: &dyn Fn(Code) -> bool| fields.clone().any(is_it);
                has(&is_place) && has(&holds_input) || fields.any(is_reader)
            }
            _ => false,
        });
        let results = cx.find(|code| match code.kind() {
            Kind::TypeAlias { ty, .. } => code.at(*ty).inside().any(is_parser_result),
            _ => false,
        });
        Names {
            holders: holders.into_iter().flat_map(Code::full_names).collect(),
            results: results.into_iter().flat_map(Code::full_names).collect(),
        }
    }
}

/// The function that each call is in.
fn functions_of<'a>(calls: &[Code<'a>]) -> Vec<Code<'a>> {
    let functions = calls.iter().map(|call| call.function());
    functions
        .map(|function| function.expect("calls are in functions"))
        .collect()
}

/// The type that some code is a method of, or its file. Two functions of one parser have
/// the same.
fn parser(code: Code) -> String {
    let names = own_type(code).map(Code::full_names);
    let name = names.and_then(|names| names.into_iter().next());
    name.unwrap_or_else(|| code.file().to_owned())
}

/// The same, but functions without a type are one parser too if their files are in the
/// same folder, unless that is all of `src`.
fn parser_or_folder(function: Code) -> String {
    let name = parser(function);
    match function.file().rsplit_once('/') {
        Some((folder, _)) if name == function.file() && !folder.ends_with("src") => {
            folder.to_owned()
        }
        _ => name,
    }
}

/// Where a serde format of your own goes one level deeper, which is a `visit_seq` or
/// `visit_map` without a limit. serde then calls the same deserializer again for what is
/// in there, so the project itself has no circle of calls.
#[expect(
    clippy::mutable_key_type,
    reason = "the hash of code is only about its place"
)]
fn nested_visits<'a>(cx: &ProjectCx<'a>, functions: &[Code<'a>], names: &Names) -> Vec<Code<'a>> {
    let formats = formats_of_serde(cx);
    if formats.is_empty() {
        return Vec::new();
    }
    // For each type that gives what is in a list or map, the formats it reads that with.
    let seeds = functions.iter().filter(|f| f.name().ends_with("_seed"));
    let gives: HashSet<(String, String)> = seeds
        .flat_map(|function| calls_in(*function, &["deserialize"]))
        .filter_map(|call| Some((parser(call), type_name(*call.args().first()?)?)))
        .collect();
    // If all it has is maps, there is no end to what is nested, so it is not a full format.
    let is_other = |code: Code| {
        let name = code.name();
        name.starts_with("visit_") && !matches!(name, "visit_map" | "visit_seq")
    };
    let has_values = functions.iter().filter(|f| f.inside().any(is_other));
    let has_values: HashSet<String> = has_values.map(|&function| parser(function)).collect();
    let is_nested = |visit: &Code| {
        let list = visit.args().first().and_then(|&list| type_name(list));
        let format = parser(*visit);
        let mut gives = gives.iter().filter(|(_, to)| *to == format);
        gives.any(|(from, _)| list.as_ref().is_none_or(|list| list == from))
    };
    let parts = functions.iter().filter(|&&function| {
        let format = parser(function);
        formats.contains(&format) && has_values.contains(&format)
    });
    let visits = parts.flat_map(|&function| calls_in(function, &["visit_map", "visit_seq"]));
    let mut called = Called::new();
    visits
        .filter(|visit| is_nested(visit) && !is_limited(&[*visit], names, &mut called))
        .collect()
}

/// The types in the project with an `impl Deserializer` of serde that read text or bytes.
fn formats_of_serde(cx: &ProjectCx) -> HashSet<String> {
    let is_of_serde = |interface: Code| {
        let mut names = interface.full_names().into_iter();
        interface.name() == "Deserializer" && names.any(|name| name.starts_with("serde"))
    };
    let formats = cx.find(|code| match code.kind() {
        Kind::Impl {
            interface: Some(interface),
            ..
        } => is_of_serde(code.at(*interface)),
        _ => false,
    });
    let targets = formats.iter().filter_map(|format| match format.kind() {
        Kind::Impl { target, .. } => Some(format.at(*target)),
        _ => None,
    });
    let formats: HashSet<String> = targets.flat_map(Code::full_names).collect();
    if formats.is_empty() {
        return formats;
    }
    // One for a tree in memory has no text, and no place in it.
    let is_input = |field: Code| {
        has_word(field.name(), POSITIONS)
            || has_word(field.name(), &["read", "reader"])
            || is_text(field)
    };
    let readers = cx.find(|code| match code.kind() {
        Kind::TypeDef { parts, .. } => parts.iter().any(|&part| is_input(code.at(part))),
        _ => false,
    });
    let readers = readers.into_iter().flat_map(Code::full_names);
    readers.filter(|name| formats.contains(name)).collect()
}

/// The calls of these methods in a function.
fn calls_in<'a>(
    function: Code<'a>,
    names: &'static [&'static str],
) -> impl Iterator<Item = Code<'a>> {
    let calls = function.inside();
    calls.filter(|code| {
        matches!(code.kind(), Kind::MethodCall { .. }) && names.contains(&code.name())
    })
}

/// The name of the type of a value, such as the `self.de` in `&mut *self.de`.
fn type_name(mut value: Code) -> Option<String> {
    while let Kind::Borrow { value: of, .. } | Kind::Unary { value: of, .. } = value.kind() {
        value = value.at(*of);
    }
    Some(value.type_of()?.name)
}

/// What a function reads from.
#[derive(Clone, Copy, PartialEq)]
enum Input<'a> {
    /// Something that knows how far it is, with the name of the variable.
    Reader(&'a str),
    /// How far it is in a list or text, as in `parse(tokens, &mut pos)`.
    Place(&'a str),
    /// What nom and winnow take and give back.
    Combinator,
    /// A `&str` or `&[u8]`, with the name of the variable.
    Text(&'a str),
}

fn input<'a>(function: Code<'a>, names: &Names) -> Option<Input<'a>> {
    let Kind::Function { params, result, .. } = function.kind() else {
        return None;
    };
    let is_result = |ty: Code| {
        let mut all = ty.full_names().into_iter();
        is_parser_result(ty) || all.any(|name| names.results.contains(&name))
    };
    if result.is_some_and(|result| function.at(result).inside().any(is_result)) {
        return Some(Input::Combinator);
    }
    let params: Vec<Code> = params.iter().map(|&param| function.at(param)).collect();
    if let Some(&reader) = params.iter().find(|&&param| is_reader(param, names)) {
        return Some(Input::Reader(variable(reader)));
    }
    let is_place =
        |param: Code| param.text().ends_with("&mut usize") && has_word(variable(param), POSITIONS);
    if let Some(&place) = params.iter().find(|&&param| is_place(param)) {
        return Some(Input::Place(variable(place)));
    }
    let first = params.iter().find(|&&param| variable(param) != "self")?;
    let is_text =
        is_text(*first) && has_word(function.name(), PARSES) && !has_word(variable(*first), PLACES);
    is_text.then(|| Input::Text(variable(*first)))
}

/// Whether an input of a function gives its data piece by piece.
fn is_reader(param: Code, names: &Names) -> bool {
    let Kind::Param { pattern, ty, .. } = param.kind() else {
        return false;
    };
    // Nobody can take something out of a plain `&Parser`.
    let text = param.text();
    if text.contains('&') && !text.contains("mut ") {
        return false;
    }
    if variable(param) == "self" {
        let is_holder = |ty: Code| {
            ty.full_names()
                .iter()
                .any(|name| names.holders.contains(name))
        };
        return own_type(param).is_some_and(|ty| is_reader_name(ty.name()) || is_holder(ty));
    }
    let Some(ty) = ty.map(|ty| param.at(ty)) else {
        return false;
    };
    // Others give what to write next.
    let is_input = || {
        let name = param.function().map_or("", |function| function.name());
        has_word(variable(param), INPUTS) || has_word(name, PARSES)
    };
    let is_name = |name: &str| {
        is_reader_name(name) || text.contains("&mut ") && ITERATORS.contains(&name) && is_input()
    };
    let bounds = || param.function().into_iter().flat_map(bounds);
    let is_generic = |name: &str| {
        let mut bounds = bounds();
        bounds.any(|(of, bound)| of == name && is_name(bound))
    };
    // For `type Input<'a> = Peekable<Chars<'a>>`.
    let is_alias = || {
        let ty = param.at(*pattern).type_of();
        let last = |name: &str| is_name(name.rsplit("::").next().unwrap_or(name));
        !text.contains("Self::")
            && ty.is_some_and(|ty| ty.with_parts().any(|part| last(&part.name)))
    };
    has_type_named(ty, |name| is_name(name) || is_generic(name))
        // `&mut &[u8]` moves forward when it is read.
        || text.contains("mut &") && is_text(param)
        || is_alias()
}

fn is_reader_name(name: &str) -> bool {
    EXACT_READERS.contains(&name) || READERS.iter().any(|reader| name.ends_with(reader))
}

fn is_parser_result(ty: Code) -> bool {
    matches!(ty.kind(), Kind::NamedType { .. })
        && (PARSER_RESULTS.contains(&ty.name()) || ty.is_named("winnow::Result"))
}

/// `T` and `Read` for each `T: Read` of a function.
fn bounds<'a>(function: Code<'a>) -> Vec<(&'a str, &'a str)> {
    let mut found = Vec::new();
    for code in function.inside() {
        let Kind::Other { name, children } = code.kind() else {
            continue;
        };
        if !matches!(*name, "type_parameter" | "where_predicate") {
            continue;
        }
        let Some((&of, bounds)) = children.split_first() else {
            continue;
        };
        let bounds = bounds.iter().flat_map(|&bound| code.at(bound).inside());
        let names = bounds.filter(|bound| matches!(bound.kind(), Kind::NamedType { .. }));
        found.extend(names.map(|bound| (code.at(of).name(), bound.name())));
    }
    found
}

/// Whether an input or field is a `&str` or `&[u8]`.
fn is_text(param: Code) -> bool {
    let ty = param.text().split_once(':').map_or("", |(_, ty)| ty);
    let ty = ty.replace("mut ", "");
    let ty = ty.trim_start_matches([' ', '&']);
    // Skips a lifetime.
    let ty = match ty.starts_with('\'') {
        true => ty.split_once(' ').map_or("", |(_, ty)| ty),
        false => ty,
    };
    matches!(
        ty.trim_start_matches([' ', '&']),
        "str" | "[u8]" | "String" | "Vec<u8>"
    )
}

/// Whether a field is the text, bytes or tokens that a parser reads.
fn holds_input(field: Code) -> bool {
    let ty = field.text().split_once(": ").map_or("", |(_, ty)| ty);
    let is_list = || {
        let mut starts = ["&'", "Vec<", "[", "Box<[", "Rc<[", "Arc<["].into_iter();
        starts.any(|start| ty.starts_with(start))
    };
    is_text(field) || is_list()
}

fn has_type_named(ty: Code, is_it: impl Fn(&str) -> bool) -> bool {
    // `Self::Input` can be anything.
    let mut parts = ty
        .inside()
        .filter(|part| !part.text().starts_with("Self::"));
    parts.any(|part| matches!(part.kind(), Kind::NamedType { .. }) && is_it(part.name()))
}

/// The type in the `impl` around some code.
fn own_type(code: Code<'_>) -> Option<Code<'_>> {
    code.around().find_map(|around| match around.kind() {
        Kind::Impl { target, .. } => Some(around.at(*target)),
        _ => None,
    })
}

/// The name of the variable that an input makes. Empty if it takes something apart.
fn variable(param: Code<'_>) -> &str {
    match param.kind() {
        Kind::Param { pattern, .. } => param.at(*pattern).name(),
        _ => "",
    }
}

/// Whether some functions that call each other all read the same input, and get further in
/// it on the way. In a tree in memory, they only get other parts of the tree.
fn reads_on(steps: &[Code], functions: &[Code], names: &Names) -> bool {
    let inputs = functions.iter().map(|&function| input(function, names));
    let Some(inputs) = inputs.collect::<Option<Vec<Input>>>() else {
        return false;
    };
    let circle: HashSet<&str> = functions.iter().map(|function| function.name()).collect();
    let mut all = steps.iter().zip(functions).zip(inputs);
    all.any(|((step, function), input)| match input {
        Input::Combinator => true,
        Input::Reader(reader) => takes_some(*function, reader, &circle, names),
        // For a tree, it gets another list each time.
        Input::Place(place) => {
            passes_on(*step, is_list) && takes_some(*function, place, &circle, names)
        }
        Input::Text(text) => passes_part(*step, *function, text),
    })
}

/// Whether a function takes something out of a reader, or calls a helper that does, such as
/// `self.byte()?`.
fn takes_some(function: Code, reader: &str, circle: &HashSet<&str>, names: &Names) -> bool {
    let takes_in = |function: Code, reader: &str| {
        let mut all = function.inside();
        all.any(|code| takes(code, reader, circle))
    };
    let helpers = function.inside().filter(|call| is_on(*call, reader));
    let mut helpers = helpers.flat_map(Code::targets);
    takes_in(function, reader)
        || helpers.any(|helper| match input(helper, names) {
            Some(Input::Reader(reader)) => {
                !circle.contains(helper.name()) && takes_in(helper, reader)
            }
            _ => false,
        })
}

/// Whether some code takes the next piece out of a reader, as in `reader.next()`,
/// `Id::parse(reader)` or `self.pos += 1`.
fn takes(code: Code, reader: &str, circle: &HashSet<&str>) -> bool {
    match code.kind() {
        Kind::MethodCall { .. } | Kind::Call { .. } => {
            let name = match code.kind() {
                Kind::Call { callee, .. } => code.at(*callee).name(),
                _ => code.name(),
            };
            let first = name.split('_').next().unwrap_or(name);
            let is_get = name.starts_with("get_") && name.contains(|c: char| c.is_ascii_digit());
            (TAKES.contains(&first) || is_get) && !circle.contains(name) && is_on(code, reader)
        }
        Kind::Assign { target, op, .. } => {
            let target = code.at(*target);
            // `self.pos += 1` or `*pos = end`
            let moves = match target.kind() {
                Kind::Unary { .. } => has_word(reader, POSITIONS),
                _ => op.is_some() && has_word(target.name(), POSITIONS),
            };
            moves && root(target) == Some(reader)
        }
        _ => false,
    }
}

/// Whether some code is a call that gets this variable, or a part of it.
fn is_on(call: Code, variable: &str) -> bool {
    let mut values = call.receiver().into_iter().chain(call.args());
    values.any(|value| root(value) == Some(variable))
}

/// Whether a call gives a part of a text, and not all of it.
fn passes_part(call: Code, function: Code, text: &str) -> bool {
    let Kind::Function { params, .. } = function.kind() else {
        return false;
    };
    // In `text.split(',').map(parse)` we do not see what it gets.
    if let Kind::Path { .. } = call.kind() {
        return true;
    }
    let params: Vec<Code> = params.iter().map(|&param| function.at(param)).collect();
    // `parse(bytes, pos)` gets further too.
    let has_place = params.iter().any(|param| param.text().ends_with("usize"));
    let mut args = call.args().into_iter();
    (has_place || !passes_on(call, is_text)) && args.any(|arg| is_part(arg, text))
}

/// Whether a call passes on all of an input of its function, for the inputs that `is_it`
/// accepts.
fn passes_on(call: Code, is_it: impl Fn(Code) -> bool) -> bool {
    call.args().into_iter().any(|arg| {
        let arg = match arg.kind() {
            Kind::Borrow { value, .. } | Kind::Unary { value, .. } => arg.at(*value),
            _ => arg,
        };
        let made = arg.created_by();
        made.is_some_and(|made| matches!(made.kind(), Kind::Param { .. }) && is_it(made))
    })
}

/// Whether an input is all of a list or text, such as `&[Token]`.
fn is_list(param: Code) -> bool {
    let text = param.text();
    let has_items = text.contains('[') || text.contains("Vec<");
    !text.contains("mut ") && (has_items || is_text(param))
}

/// Whether a value is a piece of a text, also if it went through some variables. An alias
/// from a table is not, and neither is what serde_json makes of the text.
fn is_part(value: Code, text: &str) -> bool {
    const MAX_STEPS: usize = 50;

    let mut todo = vec![value];
    for _ in 0..MAX_STEPS {
        let Some(value) = todo.pop() else {
            return false;
        };
        let made = value.created_by();
        match value.kind() {
            Kind::Call { callee, args } => {
                if !matches!(value.at(*callee).name(), "from_slice" | "from_str") {
                    todo.extend(args.iter().map(|&arg| value.at(arg)));
                }
            }
            Kind::Path { .. } => match made.map(|made| (made, made.kind())) {
                Some((made, Kind::Param { .. })) => {
                    if value.name() == text || is_of_closure(made) {
                        return true;
                    }
                }
                Some((
                    made,
                    Kind::Let {
                        value: Some(from), ..
                    }
                    | Kind::LetCondition { value: from, .. }
                    | Kind::For { over: from, .. },
                )) => todo.push(made.at(*from)),
                Some((made, Kind::Arm { .. })) => {
                    let choice = made.parent();
                    if let Some(Kind::Match { on, .. }) = choice.map(|choice| choice.kind()) {
                        todo.push(made.at(*on));
                    }
                }
                _ => {}
            },
            _ => todo.extend(inner(value).map(|inner| value.at(inner))),
        }
    }
    false
}

/// In `text.split(',').map(|part| parse(part))` we do not look where `part` is from.
fn is_of_closure(param: Code) -> bool {
    let parent = param.parent();
    parent.is_some_and(|parent| matches!(parent.kind(), Kind::Closure { .. }))
}

/// The variable that a value comes from, such as `a` in `a.b[1].c()?`.
fn root(mut value: Code<'_>) -> Option<&str> {
    loop {
        match value.kind() {
            Kind::Path { segments, .. } if segments.len() == 1 => return Some(value.name()),
            _ => value = value.at(inner(value)?),
        }
    }
}

/// The `a` in `a.b`, `a[1]`, `a.c()`, `&a` and `a?`.
fn inner(value: Code) -> Option<NodeId> {
    match value.kind() {
        Kind::MethodCall { receiver: of, .. }
        | Kind::Field { of, .. }
        | Kind::Index { of, .. }
        | Kind::Unary { value: of, .. }
        | Kind::Borrow { value: of, .. }
        | Kind::OrReturn { value: of }
        | Kind::Await { value: of } => Some(*of),
        _ => None,
    }
}

/// Whether something limits how often these calls can go in a circle. That can also be in
/// a function that is called on the way, such as `self.enter()?`, or in the lexer.
#[expect(
    clippy::mutable_key_type,
    reason = "the hash of code is only about its place"
)]
fn is_limited<'a>(circle: &[Code<'a>], names: &Names, called: &mut Called<'a>) -> bool {
    let functions = functions_of(circle);
    // What another way through the parser checks does not help here.
    let others = others_in_parser(&functions, called);
    // In `self.limited(|p| p.value())`, only what is in the brackets is limited.
    let is_about_others = |call: Code| {
        let mut args = call.args().into_iter();
        args.any(|arg| matches!(arg.kind(), Kind::Closure { .. }))
            && !call.inside().any(|code| circle.contains(&code))
    };
    // We can look into a function of the project, so its name does not count.
    let says_so = |code: Code| {
        grows_stack(code)
            || is_named_limit(code) && code.targets().is_empty() && !is_about_others(code)
    };
    let (mut stops_at_zero, mut counts_down) = (false, false);
    let mut seen: HashSet<Code> = functions.iter().copied().collect();
    let mut todo: Vec<(Code, usize)> = functions.iter().map(|&function| (function, 0)).collect();
    while let Some((function, calls)) = todo.pop() {
        if compares_depth(function, false) || calls < 2 && function.inside().any(says_so) {
            return true;
        }
        if calls < 2 {
            stops_at_zero |= compares_depth(function, true);
            counts_down |= takes_from_depth(function);
        }
        if calls > 1 && !matches!(input(function, names), Some(Input::Reader(_))) {
            continue;
        }
        for call in function.inside() {
            let is_call = matches!(call.kind(), Kind::Call { .. } | Kind::MethodCall { .. });
            if !is_call || is_about_others(call) {
                continue;
            }
            for target in call.targets() {
                if seen.insert(target) && !others.contains(&target) {
                    todo.push((target, calls + 1));
                }
            }
        }
    }
    stops_at_zero && counts_down
}

/// The functions that a function calls, for each one that somebody asked about.
type Called<'a> = HashMap<Code<'a>, Vec<Code<'a>>>;

/// Everything that some functions call and that leads back to them.
#[expect(
    clippy::mutable_key_type,
    reason = "the hash of code is only about its place"
)]
fn others_in_parser<'a>(functions: &[Code<'a>], called: &mut Called<'a>) -> HashSet<Code<'a>> {
    let mut callers: HashMap<Code, Vec<Code>> = HashMap::new();
    let mut seen: HashSet<Code> = functions.iter().copied().collect();
    let mut todo = functions.to_vec();
    while let Some(function) = todo.pop() {
        let targets = || function.inside().flat_map(Code::targets).collect();
        for &target in called.entry(function).or_insert_with(targets).iter() {
            callers.entry(target).or_default().push(function);
            if seen.insert(target) {
                todo.push(target);
            }
        }
    }
    let mut back = HashSet::new();
    let mut todo = functions.to_vec();
    while let Some(function) = todo.pop() {
        let callers = callers.get(&function).into_iter().flatten();
        todo.extend(callers.filter(|&&caller| back.insert(caller)));
    }
    back
}

/// Whether some code makes the stack larger when it needs that.
fn grows_stack(code: Code) -> bool {
    let is_one_of = |names: &[&str]| names.iter().any(|name| code.is_named(name));
    match code.kind() {
        Kind::NamedType { .. } => is_one_of(&["reblessive::Stk", "reblessive::tree::Stk"]),
        Kind::Attribute { .. } => is_one_of(&["recursive::recursive"]),
        Kind::Call { .. } => code.targets().is_empty() && is_one_of(GROWS_STACK),
        _ => false,
    }
}

/// Whether some code calls something that limits recursion, going by its name.
fn is_named_limit(code: Code) -> bool {
    let name = match code.kind() {
        Kind::Call { callee, .. } => code.at(*callee).name(),
        Kind::Macro { path, .. } => code.at(*path).name(),
        Kind::MethodCall { .. } => code.name(),
        _ => return false,
    };
    has_word(name, &["recurse", "recursion"])
}

/// Whether a function compares how deep it is with something. That something is 0 for
/// `with_zero`, and anything else without it.
fn compares_depth(function: Code, with_zero: bool) -> bool {
    let is_zero = |code: Code| code.text() == "0";
    let is_it = |code: Code| match code.kind() {
        Kind::Binary { op, left, right } => {
            let [left, right] = [*left, *right].map(|side| code.at(side));
            matches!(code.text_of(*op), "<" | ">" | "<=" | ">=" | "==" | "!=")
                && (is_from_depth(left) || is_from_depth(right))
                && with_zero == (is_zero(left) || is_zero(right))
        }
        Kind::MethodCall { receiver, .. } => {
            let depth = code.at(*receiver);
            // `255u8.checked_add(1)` is an error, but nobody gets to the end of a `usize`.
            let is_small = || depth.type_of().is_none_or(|ty| ty.name == "u8");
            let stops = match code.name() {
                "checked_sub" => true,
                "checked_add" => is_small(),
                _ => false,
            };
            !with_zero && stops && is_from_depth(depth)
        }
        Kind::Match { on, .. } => with_zero && is_from_depth(code.at(*on)),
        _ => false,
    };
    function
        .inside()
        .any(|code| is_it(code) && !is_for_debugging(code))
}

/// Whether some code is in a `debug_assert!` or the like, which a release build leaves out.
fn is_for_debugging(code: Code) -> bool {
    code.around().any(|around| match around.kind() {
        Kind::Macro { path, .. } => around.at(*path).name().starts_with("debug"),
        _ => false,
    })
}

/// Whether a function takes one off a depth, and did not add one before that. A parser that
/// counts up does not stop at 0.
fn takes_from_depth(function: Code) -> bool {
    let is_less = function.inside().find_map(|code| {
        let (depth, change) = match code.kind() {
            Kind::Binary { op, left, .. }
            | Kind::Assign {
                op: Some(op),
                target: left,
                ..
            } => (*left, code.text_of(*op)),
            Kind::MethodCall { receiver, .. } => (*receiver, code.name()),
            _ => return None,
        };
        let is_less = match change {
            "+" | "+=" | "saturating_add" => false,
            "-" | "-=" | "saturating_sub" => true,
            _ => return None,
        };
        is_from_depth(code.at(depth)).then_some(is_less)
    });
    is_less == Some(true)
}

/// Whether a value says how deep the parser is, or is made from that, such as
/// `self.depth + 1`. What a function of the project makes of it is something else.
fn is_from_depth(value: Code) -> bool {
    let mut parts = vec![value];
    while let Some(part) = parts.pop() {
        if is_depth(part) {
            return true;
        }
        match part.kind() {
            Kind::Binary { left, right, .. } => parts.extend([part.at(*left), part.at(*right)]),
            Kind::Cast { value: from, .. } => parts.push(part.at(*from)),
            // `usize::from(depth)`
            Kind::Call { args, .. } if part.targets().is_empty() => {
                parts.extend(args.iter().map(|&arg| part.at(arg)));
            }
            Kind::Call { .. } => {}
            _ => parts.extend(inner(part).map(|from| part.at(from))),
        }
    }
    false
}

/// Whether a value says how deep the parser is, by its name. One that starts at 0 in the
/// same function counts something else, such as brackets.
fn is_depth(value: Code) -> bool {
    let is_value = matches!(
        value.kind(),
        Kind::Path { .. } | Kind::Field { .. } | Kind::MethodCall { .. }
    );
    let starts_here = |made: Code| match made.kind() {
        Kind::Let {
            value: Some(first), ..
        } => matches!(made.at(*first).kind(), Kind::Literal(_)),
        _ => false,
    };
    is_value && has_word(value.name(), DEPTHS) && !value.created_by().is_some_and(starts_here)
}

/// Whether one of the words in a name such as `max_depth` is one of these.
fn has_word(name: &str, words: &[&str]) -> bool {
    name.split('_')
        .any(|word| words.iter().any(|known| word.eq_ignore_ascii_case(known)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    fn finds(code: &str, count: usize) {
        check(EndlessNesting).file("src/lib.rs", code).finds(count);
    }

    #[test]
    fn examples_fit() {
        check(EndlessNesting).examples_fit();
    }

    #[test]
    fn parsers_are_found() {
        for code in [
            "impl Parser { fn value(&mut self) -> V { match self.next() { b'[' => self.list(), _ => V } }
                fn list(&mut self) -> V { while self.peek() != b']' { l.push(self.value()); } l } }",
            "impl Parser { fn value(&mut self) -> V { self.pos += 1; V::Not(Box::new(self.value())) } }",
            "fn parse_value(s: &str) -> V { if s.starts_with('[') { return V::List(parse_value(&s[1..])); } V::None }",
            "fn parse_list(s: &str) -> V { let inside = s.trim(); inside.split(',').map(parse_list).collect() }",
            "fn parse_list(s: &str) -> V { for part in split(s) { l.push(parse_list(part)); } l }",
            // This counts the brackets in the text, and starts again each time.
            "fn parse_list(s: &str) -> V { let mut depth = 0; for c in s.chars() {
                if c == ',' && depth == 0 { l.push(parse_list(&s[1..])); } } l }",
            "fn parse(b: &[u8], at: usize) -> V { if b[at] == b'[' { return parse(b, at + 1); } V::None }",
            "fn value(r: &mut &[u8]) -> V { if r.read_u8()? == 1 { return Box::new(value(r)?); } V::None }",
            "fn skip<B>(b: &mut B) where B: Buf { if b.get_u8() == 1 { skip(b); } }",
            "fn skip<R: Read>(r: &mut R) -> Result<()> { if r.read_u8()? == 1 { skip(r)?; } Ok(()) }",
            "fn skip(r: &mut impl Read) -> Result<()> { if r.read_u8()? == 1 { skip(r)?; } Ok(()) }",
            "fn expr(t: &mut Peekable<Iter<Token>>) -> E { match t.next() { Some(Token::Open) => expr(t), _ => E } }",
            "impl Set { fn parse(r: Reader) -> Set { let id = r.get_u16(); Set(Prop::parse(id, r)) } }
                impl Prop { fn parse(id: Id, r: Reader) -> Prop { Prop::Set(Set::parse(r)) } }",
            "fn value(input: &str) -> IResult<&str, V> { alt((list, number)).parse(input) }
                fn list(input: &str) -> IResult<&str, V> { delimited(tag(\"[\"), value, tag(\"]\")).parse(input) }",
            "type Res<'a, T> = IResult<&'a str, T, VerboseError<&'a str>>;
                fn value(input: &str) -> Res<'_, V> { preceded(tag(\"!\"), value)(input) }",
            "use winnow::Result; fn value(input: &mut Stream<'_>) -> Result<V> { preceded('!', value).parse_next(input) }",
            // Lists of tokens, and how far it is.
            "fn atom(tokens: &[Token], pos: &mut usize) -> E { *pos += 1; match tokens[*pos] { Token::Open => atom(tokens, pos), _ => E } }",
            "fn atom(tokens: &mut VecDeque<Token>) -> E { match tokens.pop_front() { Some(Token::Open) => atom(tokens), _ => E } }",
            "fn list<I>(chars: &mut I) -> V where I: Iterator<Item = char> { match chars.next() { Some('(') => list(chars), _ => V } }",
            "type Letters<'a> = std::iter::Peekable<std::str::Chars<'a>>;
                fn list(all: &mut Letters<'_>) -> V { match all.next() { Some('(') => list(all), _ => V } }",
            // Not called a parser, but it holds a reader or a place.
            "struct Image<R> { input: BufReader<R> } impl<R> Image<R> {
                fn part(&mut self) { if self.input.read_u8()? == 1 { self.part(); } } }",
            "struct State { tokens: Vec<Token>, position: usize } impl State {
                fn part(&mut self) { self.position += 1; if self.is_open() { self.part(); } } }",
            "fn frame(src: &mut BytesMut) -> F { match src.get_u8() { b'*' => frame(src), _ => F } }",
            "impl FromStr for Filter { fn from_str(s: &str) -> Result<Self> {
                match s.strip_prefix(\"not \") { Some(s) => Filter::from_str(s), None => Filter::Word(s) } } }",
        ] {
            finds(code, 1);
        }
    }

    const VALUE: &str = "impl Parser { fn value(&mut self) -> V { match self.next() {
        b'[' => self.list(), b'!' => self.value(), _ => V } } }";

    /// One that counts brackets says nothing about how often the parser calls itself, and
    /// neither does a limit that only some of the input gets to.
    #[test]
    fn other_limits_do_not_help() {
        for code in [
            "impl Parser { fn list(&mut self) -> V { if self.depth > 9 { return V; } self.value() } }",
            "impl Parser { fn list(&mut self) -> V { self.limit_recursion(|p| p.visit()) } }",
            "impl Parser { fn list(&mut self) -> V { if self.items > 9 { return V; } self.value() } }",
        ] {
            finds(&format!("{VALUE} {code}"), 1);
        }
    }

    /// Something with the right name that does not stop anything.
    #[test]
    fn a_name_is_not_a_limit() {
        for code in [
            // It counts up, so 0 is only where it starts.
            "fn skip(r: &mut impl Read, depth: u8) { if r.is_empty() && depth > 0 { return; } r.read_u8(); skip(r, depth + 1); }",
            "impl Parser { fn value(&mut self) { self.token(); self.value(); }
                fn token(&mut self) { match self.next() { '(' => self.depth += 1, ')' => self.depth -= 1, _ if self.depth > 0 => {} } } }",
            // That is about what comes back.
            "fn skip(r: &mut impl Read, depth: u8) -> V { r.read_u8(); match skip(r, depth + 1) { V::A => V::B, v => v } }",
            "fn skip(r: &mut impl Read, depth: u8) -> bool { r.read_u8(); skip(r, depth + 1) == true }",
            "fn skip(r: &mut impl Read, depth: u8) { debug_assert!(depth < 9); r.read_u8(); skip(r, depth + 1); }",
            "fn skip(r: &mut impl Read, depth: usize) { r.read_u8(); skip(r, depth.checked_add(1)?); }",
            // How many bytes there are.
            "fn skip(r: &mut impl Read, remaining: u64) { if remaining == 0 { return; } skip(r, remaining - r.read_u64()); }",
            // These look like a limit, but we can see that they are not.
            "impl Parser { fn value(&mut self) { self.next(); self.recurse(|p| p.pos += 1); self.value(); } fn recurse(&mut self, f: impl Fn(&mut Self)) { f(self) } }",
            "mod stacker { pub fn maybe_grow(f: impl Fn()) { f() } } fn skip(r: &mut impl Read) { r.read_u8(); stacker::maybe_grow(|| skip(r)); }",
        ] {
            finds(code, 1);
        }
    }

    /// One counter in the parser can fix all of them.
    #[test]
    fn each_parser_is_reported_once() {
        let list = "impl Parser { fn list(&mut self) -> V { self.next(); self.list() } }";
        let code = format!("{VALUE} {list}");
        finds(&code, 1);
        let found = check(EndlessNesting).file("src/lib.rs", &code).run();
        assert!(
            found[0]
                .message()
                .ends_with("The same parser has more calls like this: 1")
        );

        let list = "impl Parser { fn list(&mut self) -> V { self.next(); self.value() } }";
        let found = check(EndlessNesting)
            .file("src/lib.rs", &format!("{VALUE} {list}"))
            .run();
        assert_eq!(found[0].message(), MESSAGE);

        let one = "fn parse_one(p: &mut Parser) -> V { p.next(); parse_one(p) }";
        let two = "fn parse_two(p: &mut Parser) -> V { p.next(); parse_two(p) }";
        check(EndlessNesting)
            .file("src/parser/one.rs", one)
            .file("src/parser/two.rs", two)
            .finds(1);
        check(EndlessNesting)
            .file("src/json/one.rs", one)
            .file("src/toml/two.rs", two)
            .finds(2);
    }

    #[test]
    fn strange_code_does_not_take_forever() {
        // Nine ways from each variable to the one before.
        let lets = (1..20).map(|n| format!("let a{n} = f({});", format!("a{}, ", n - 1).repeat(9)));
        let lets: String = lets.collect();
        finds(
            &format!("fn parse(s: &str) -> V {{ let a0 = 1; {lets} parse(a19) }}"),
            0,
        );
        let functions = (0..300).map(|n| {
            format!(
                "fn f{n}(&mut self) {{ self.next(); self.f{}(); self.f{}(); }}",
                (n + 1) % 300,
                n * 7 % 300
            )
        });
        let functions: String = functions.collect();
        check(EndlessNesting)
            .file("src/lib.rs", &format!("impl Parser {{ {functions} }}"))
            .run();
    }

    #[test]
    fn a_limit_is_enough() {
        for code in [
            "fn skip(r: &mut impl Read, depth: u8) { if depth > 9 { return; } r.read_u8(); skip(r, depth + 1); }",
            "fn skip(r: &mut impl Read, depth: u8) { if depth == 0 { return; } r.read_u8(); skip(r, depth - 1); }",
            "fn skip(r: &mut impl Read, depth: u8) { if usize::from(depth) > MAX { return; } r.read_u8(); skip(r, depth + 1); }",
            "impl Context { fn enter(&self) -> Context { Context { recurse_count: self.recurse_count - 1 } }
                fn check(&self) -> Result<()> { if self.recurse_count == 0 { Err(E) } else { Ok(()) } } }
                fn skip(r: &mut impl Read, cx: Context) { cx.check()?; r.read_u8(); skip(r, cx.enter()); }",
            "fn skip(r: &mut impl Read, depth: u8) { r.read_u8(); skip(r, depth.checked_sub(1)?); }",
            "fn skip(r: &mut impl Read) { r.read_u8(); stacker::maybe_grow(1, 2, || skip(r)); }",
            "#[recursive::recursive] fn skip(r: &mut impl Read) { r.read_u8(); skip(r); }",
            "use reblessive::Stk; async fn skip(s: &mut Stk, r: &mut Reader) { r.read_u8(); s.run(|s| skip(s, r)).await; }",
            "impl Parser { fn value(&mut self) { self.next(); self.enter()?; self.value(); }
                fn enter(&mut self) -> Result<()> { self.depth += 1; if self.depth == MAX { return Err(E); } Ok(()) } }",
            // With a limit in the lexer, which sees each bracket first.
            "impl Parser { fn value(&mut self) { self.token(); self.value(); } fn token(&mut self) { self.lexer.next(); } }
                struct Parser { lexer: Lexer } impl Lexer { fn next(&mut self) { self.bracket(); }
                fn bracket(&mut self) { self.nesting.checked_add(1)?; } }",
            "impl Parser { fn value(&mut self) { self.next(); self.limited(|p| p.value()); }
                fn limited(&mut self, f: impl FnOnce(&mut Self)) { let left = self.depth.checked_sub(1)?; f(self); } }",
            "impl Parser { fn value(&mut self) { self.next(); check_recursion!(self); self.value(); } }",
            "fn value(input: &str) -> IResult<&str, V> { preceded(tag(\"!\"), recurse(value)).parse(input) }",
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn other_recursion_is_left_alone() {
        for code in [
            // Trees, folders and names that lead to others.
            "fn walk(node: &Node) { for child in &node.children { walk(child); } }",
            "fn walk(dir: &Path) { for entry in dir.read_dir()? { walk(&entry?.path()); } }",
            "fn parse_type(ty: &Type) -> T { parse_type(&ty.inner) }",
            "impl Parser { fn resolve(&mut self, ty: &Type) { self.resolve(&ty.inner); } }",
            "impl Parser { fn size(&self) -> usize { self.next.size() } }",
            "fn visit(cursor: Cursor) { for child in cursor.node().children() { visit(child); } }",
            "fn find(nodes: &[Node], index: &mut usize) { for node in nodes { *index += 1; find(&node.children, index); } }",
            "fn draw(nodes: Iter<Node>) { for node in nodes { nodes.next(); draw(node.children.iter()); } }",
            "impl Load for Value { fn from_fb(input: Self::Input<'_>) -> V { input.read_u8(); Value::from_fb(input) } }",
            "fn load(name: &str) { load(&find(name)); }",
            "fn parse_file(path: &str) { for include in includes(path) { parse_file(include); } }",
            "fn parse_color(name: &str, all: &Colors) -> C { if let Some(other) = all.get(name) { return parse_color(other, all); } C }",
            // Another way to read the same text.
            "fn parse_spec(spec: &str, sep: char) -> S { if sep == ':' { return parse_spec(spec, '.'); } S }",
            // JSON in a string in JSON gets much longer each time.
            "fn parse_json(raw: &str) -> V { let inner = serde_json::from_str::<String>(raw)?; parse_json(&inner) }",
            // These take the next number or place to write to, and not input.
            "fn write_all(values: &[Node], ids: &mut impl Iterator<Item = u64>) { for v in values { ids.next(); write_all(&v.inner, ids); } }",
            "struct Visitor { next_index: usize, mask: Mask } impl Visitor {
                fn visit(&mut self, node: &Node) { self.next_index += 1; for n in &node.children { self.visit(n); } } }",
            "struct Generator { block_index: usize, blocks: Option<Vec<Block>> } impl Generator {
                fn write(&mut self, node: &Node) { self.block_index += 1; self.write(&node.body); } }",
            // Only the compiler reads this.
            "fn kind(input: syn::parse::ParseStream) -> K { input.parse(); kind(input) }",
            "impl Parser { fn peek(&mut self) -> T { if self.token.is_none() { self.token = self.next(); return self.peek(); } T } }",
            // No recursion.
            "impl Parser { fn all(&mut self) { while let Some(x) = self.next() { self.one(x); } } fn one(&mut self, x: X) {} }",
        ] {
            finds(code, 0);
        }
        let code = "fn skip(r: &mut impl Read) { r.read_u8(); skip(r); }";
        check(EndlessNesting).file("tests/a.rs", code).finds(0);
    }

    /// A list that is read with the format of `ty`, which has `field`.
    fn format(ty: &str, field: &str, visit: &str) -> String {
        format!(
            "use serde::de; pub struct {ty}<'de> {{ {field} }} struct Items<'a, 'de> {{ de: &'a mut {ty}<'de> }}
            impl<'de> de::Deserializer<'de> for &mut {ty}<'de> {{
                fn deserialize_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value> {{ {visit} }} }}
            impl<'de> de::SeqAccess<'de> for Items<'_, 'de> {{
                fn next_element_seed<T>(&mut self, seed: T) -> Result<Option<T::Value>> {{
                    seed.deserialize(&mut *self.de).map(Some) }} }}"
        )
    }

    #[test]
    fn formats_of_serde() {
        let text = "if self.eat(b'\"') { return visitor.visit_str(self.word()); }";
        let list = "visitor.visit_seq(Items { de: self })";
        let visit = &format!("{text} {list}");
        for field in [
            "text: &'de str",
            "input: &'de [u8], index: usize",
            "read: R",
            "pos: &'de mut usize",
        ] {
            finds(&format("Json", field, visit), 1);
        }
        // A tree in memory.
        finds(&format("Value", "items: Vec<Value>", visit), 0);
        // One of the sections in a file, which only has other ones by name.
        finds(&format("Section", "text: &'de str", list), 0);
        for limit in [
            "if self.depth == 0 { return Err(E); } self.depth -= 1;",
            "check_recursion!(self);",
        ] {
            let visit = format!("{text} {limit} {list}");
            finds(&format("Json", "text: &'de str", &visit), 0);
        }
        // What is in it is read with another format.
        let flat = format("Json", "text: &'de str", visit)
            .replace("&mut *self.de", "Text(self.de.word())");
        finds(&flat, 0);
    }
}
