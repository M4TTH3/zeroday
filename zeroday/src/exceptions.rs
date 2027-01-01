use zeroday::sdk::{Code, Findings, Kind, ProjectCx};

/// Where something is fine that a rule reports everywhere else.
pub trait Exception {
    /// A file such as `names.rs` or `build/body.rs`, or a function or constant in one, such as
    /// `names.rs::is_known`.
    fn place(&self) -> &str;

    /// Whether this code is fine there.
    fn allows(&self, _: Code) -> bool {
        true
    }
}

impl Exception for &str {
    fn place(&self) -> &str {
        self
    }
}

/// Reports all code that fits, apart from these exceptions.
pub fn report_others(
    cx: &ProjectCx,
    out: &mut Findings,
    exceptions: &[impl Exception],
    fits: impl Fn(Code) -> bool,
    message: &str,
) {
    let mut is_used = vec![false; exceptions.len()];
    for code in cx.find(|code| fits(code) && !code.is_test()) {
        let mut all = exceptions.iter();
        match all.position(|one| is_in(code, one.place()) && one.allows(code)) {
            Some(number) => is_used[number] = true,
            None => {
                out.report(code, message);
            }
        }
    }
    // An exception that nobody needs would hide the next one.
    for (unused, _) in exceptions
        .iter()
        .zip(is_used)
        .filter(|(_, is_used)| !is_used)
    {
        cx.note_unused("the list of exceptions", unused.place());
    }
}

fn is_in(code: Code, place: &str) -> bool {
    let (file, name) = place.split_once("::").unwrap_or((place, ""));
    let is_file = code
        .file()
        .strip_suffix(file)
        .is_some_and(|folder| folder.ends_with('/'));
    let around = code.around().find_map(|code| match *code.kind() {
        Kind::Function { name, .. } | Kind::Global { name, .. } => Some(code.text_of(name)),
        _ => None,
    });
    is_file && (name.is_empty() || around == Some(name))
}
