//! A file that rust-analyzer wrote.

use zeroday_scip::{Index, PartKind};

const FOLDER: &str = "../system-tests/tests/fixtures/index";

/// The code and the names in it, as the line, the text and the parts of the symbol.
fn names() -> Vec<(usize, String, String, bool)> {
    let index = Index::read(&std::fs::read(format!("{FOLDER}/index.scip")).unwrap()).unwrap();
    let text = std::fs::read_to_string(format!("{FOLDER}/src/lib.rs")).unwrap();
    let ends = text.match_indices('\n').map(|(byte, _)| byte as u32 + 1);
    let lines: Vec<u32> = std::iter::once(0).chain(ends).collect();
    let mut documents = index.documents.iter();
    let document = documents.find(|document| document.path == "src/lib.rs");
    let document = document.unwrap();
    let names = document.names.iter().filter_map(|name| {
        let place = document.place(name, &text, &lines).unwrap();
        // A local variable has none.
        let symbol = index.symbol(name.symbol)?;
        let parts = symbol.parts.iter().map(|part| match part.kind {
            PartKind::Method => format!("{}()", part.name),
            _ => part.name.clone(),
        });
        let parts = parts.collect::<Vec<_>>().join(" ");
        let line = text[..place.start].matches('\n').count() + 1;
        let full = format!("{} {parts}", symbol.package);
        Some((line, text[place].to_owned(), full, name.is_definition))
    });
    names.collect()
}

#[test]
fn every_method_is_found() {
    let names = names();
    let sends = names.iter().filter(|(_, text, ..)| text == "send");
    let sends: Vec<(&str, bool)> = sends.map(|(.., full, is)| (&**full, *is)).collect();
    let expected = [
        ("shop lib impl Db send()", true),
        ("shop lib impl Mail send()", true),
        ("shop lib impl Db send()", false),
        ("shop lib impl Mail send()", false),
        ("std lib sync mpsc impl Sender<T> send()", false),
    ];
    assert_eq!(sends, expected);
    let find = |wanted: &str| names.iter().any(|(.., full, _)| full == wanted);
    assert!(find("shop lib Store find()"));
    assert!(find("shop lib impl Db Store find()"));
}

#[test]
fn half_a_file_is_an_error() {
    let bytes = std::fs::read(format!("{FOLDER}/index.scip")).unwrap();
    assert!(Index::read(&bytes[..bytes.len() - 1]).is_err());
    assert!(Index::read(b"").is_err());
    assert!(Index::read(b"not an index").is_err());
}
