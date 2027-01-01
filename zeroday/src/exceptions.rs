use zeroday::sdk::{Code, Findings, Kind, ProjectCx};

/// Reports all code that fits, apart from what is in one of these places. Each is a file such as
/// `names.rs`, or a function or constant in one, such as `names.rs::is_known`.
pub fn report_others(
    cx: &ProjectCx,
    out: &mut Findings,
    exceptions: &[&str],
    fits: impl Fn(Code) -> bool,
    message: &str,
) {
    let mut is_used = vec![false; exceptions.len()];
    for code in cx.find(|code| fits(code) && !code.is_test()) {
        match exceptions.iter().position(|place| is_in(code, place)) {
            Some(number) => is_used[number] = true,
            None => {
                out.report(code, message);
            }
        }
    }
    // An exception that nobody needs would hide the next one.
    for (place, _) in exceptions
        .iter()
        .zip(is_used)
        .filter(|(_, is_used)| !is_used)
    {
        cx.note_unused("the list of exceptions", place);
    }
}

fn is_in(code: Code, place: &str) -> bool {
    let (file, name) = place.split_once("::").unwrap_or((place, ""));
    let is_file = code.file().rsplit('/').next() == Some(file);
    let around = code.around().find_map(|code| match *code.kind() {
        Kind::Function { name, .. } | Kind::Global { name, .. } => Some(code.text_of(name)),
        _ => None,
    });
    is_file && (name.is_empty() || around == Some(name))
}
