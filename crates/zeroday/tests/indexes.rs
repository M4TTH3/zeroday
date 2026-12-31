//! Checks that a rule can ask whether a list surely has an item with some index.

use zeroday::check;
use zeroday::sdk::{Code, Findings, Kind, Plugin, ProjectCx};

struct Unchecked;

impl Plugin for Unchecked {
    fn id(&self) -> &'static str {
        "unchecked"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let maximums = cx.maximums();
        for code in cx.find(|code| matches!(code.kind(), Kind::Index { .. })) {
            let Kind::Index { of, index } = *code.kind() else {
                continue;
            };
            let (list, index) = (code.at(of), code.at(index));
            let fits = |code: Code| {
                let mut known = maximums.iter().filter(|one| one.uses().contains(&code));
                known.any(|one| one.fits_in(list))
            };
            if !fits(index) {
                out.report(code, "nobody looked if there are so many");
            }
        }
    }
}

const REST: &str = "
    pub struct Index { rows: Vec<u8> }
    impl Index {
        fn check(&self, i: usize) -> Result<(), E> {
            if i >= self.rows.len() { return Err(E); }
            Ok(())
        }
    }
    pub struct Table {
        rows: Vec<u8>,
        other: Vec<u8>,
        limit: usize,
        index: Index,
        cell: RefCell<Vec<u8>>,
    }
    fn check(i: usize, all: &[u8]) -> Result<(), E> { if i >= all.len() { return Err(E); } Ok(()) }
    static ROWS: [u8; 3] = [1, 2, 3];
    fn check_fixed(i: usize) -> Result<(), E> {
        if i >= ROWS.len() { return Err(E); }
        Ok(())
    }
    fn check_twice(i: usize, all: &[u8]) -> Result<(), E> { check(i, all)?; Ok(()) }
    fn check_second(i: usize, _all: &[u8], other: &[u8]) -> Result<(), E> { check(i, other) }
    fn check_all(i: usize, given: &[u8]) -> Result<(), E> {
        let all = &given;
        let count = all.len();
        if i >= count { return Err(E); }
        Ok(())
    }
    fn check_less(i: usize, all: &[u8]) -> Result<(), E> {
        if i > all.len() - 1 { return Err(E); }
        Ok(())
    }
    fn check_named(i: usize, all: &[u8]) -> Result<(), E> {
        let count = all.len();
        if i < count { Ok(()) } else { Err(E) }
    }
    fn has(all: &[u8], i: usize) -> bool { i < all.len() }
    fn check_and_clear(i: usize, all: &mut Vec<u8>) -> Result<(), E> {
        if i >= all.len() { return Err(E); }
        all.clear();
        Ok(())
    }
    fn check_or_same(i: usize, all: &[u8]) -> Result<(), E> {
        if i > all.len() { return Err(E); }
        Ok(())
    }
    impl Table {
        fn check(&self, i: usize) -> Result<(), E> {
            if i >= self.rows.len() { return Err(E); }
            Ok(())
        }
        fn has(&self, i: usize) -> bool { i < self.rows.len() }
        fn check_index(&self, i: usize) -> Result<(), E> { self.index.check(i) }
        fn check_cell(&self, i: usize) -> Result<(), E> {
            if i >= self.cell.borrow().len() { return Err(E); }
            Ok(())
        }
        fn clear(&self) { self.cell.borrow_mut().clear(); }
        fn check_limit(&self, i: usize) -> Result<(), E> {
            if i >= self.limit { return Err(E); }
            Ok(())
        }
    }";

#[track_caller]
fn finds(count: usize, inputs: &str, bodies: &[&str]) {
    for body in bodies {
        let code = format!(
            "use std::cell::RefCell; {REST} pub fn f({inputs}) -> Result<u8, E> {{ {body} }}"
        );
        let found = check(Unchecked).file("src/lib.rs", &code).run();
        assert_eq!(found.len(), count, "{body}");
    }
}

#[test]
fn an_index_that_is_there() {
    finds(
        0,
        "i: usize, rows: &[u8], names: &mut Vec<u8>, table: &mut Table",
        &[
            "if i >= rows.len() { return Err(E); } Ok(rows[i])",
            "if i < rows.len() { Ok(rows[i]) } else { Err(E) }",
            "let count = rows.len(); if i < count { Ok(rows[i]) } else { Err(E) }",
            "let all = &rows; if i < rows.len() { Ok(all[i]) } else { Err(E) }",
            "Ok(rows[i % rows.len()])",
            "Ok(rows[i.min(rows.len() - 1)])",
            "let last = rows.len() - 1; Ok(rows[i.min(last)])",
            "let mut sum = 0; for i in 0..rows.len() { sum += rows[i]; } Ok(sum)",
            "let mut sum = 0; for (i, _) in rows.iter().enumerate() { sum += rows[i]; } Ok(sum)",
            "let at = rows.iter().position(|row| *row == 3).ok_or(E)?; Ok(rows[at])",
            "for (i, name) in names.iter_mut().enumerate() { if *name == 3 { return Ok(names[i]); } } Err(E)",
            "if i >= table.rows.len() { return Err(E); } Ok(table.rows[i])",
            // A list that gets longer still has it.
            "if i >= names.len() { return Err(E); } names.push(1); Ok(names[i])",
            "if i >= names.len() { return Err(E); } names[i] = 3; Ok(names[i])",
            "let count = names.len(); for i in 0..count { names[i] = 0; } Err(E)",
            "let count = table.rows.len(); for i in 0..count { table.rows[i] = 0; } Err(E)",
            "let mut all = rows.to_vec(); all.sort(); let n = all.len(); if i < n { Ok(all[i]) } else { Err(E) }",
            "let n = rows.len(); let last = n - 1; if i > last { return Err(E); } Ok(rows[i])",
            "for i in 0..rows.len().min(names.len()) { names[i] = 1; if rows[i] == 3 { break; } } Err(E)",
            "for i in 0..rows.len().saturating_sub(1) { if rows[i] == 3 { break; } } Err(E)",
            "for i in 0..rows.len() / 2 { if rows[i] == 3 { break; } } Err(E)",
            "if i < rows.len() - 1 { return Ok(rows[i]); } Err(E)",
            "if i > rows.len() / 2 - 1 { return Err(E); } Ok(rows[i])",
            "check_fixed(i)?; Ok(ROWS[i])",
            "for i in 0..rows.len() - 1 { if rows[i] == 3 { break; } } Err(E)",
            "if i >= rows.len() { return Err(E); } let get = |n: u8| rows[i] + n; Ok(get(1))",
            "let j = i; if j >= rows.len() { return Err(E); } let k = j; Ok(rows[k])",
        ],
    );
}

#[test]
fn a_function_that_checks_the_index() {
    finds(
        0,
        "i: usize, rows: &[u8], names: &mut Vec<u8>, table: &mut Table",
        &[
            "check(i, rows)?; Ok(rows[i])",
            "check(i, &rows)?; Ok(rows[i])",
            "check(i, names)?; names.push(1); Ok(names[i])",
            "check(i, &table.rows)?; Ok(table.rows[i])",
            "check_named(i, rows)?; Ok(rows[i])",
            "check_less(i, rows)?; Ok(rows[i])",
            "check_twice(i, rows)?; Ok(rows[i])",
            "check_all(i, rows)?; Ok(rows[i])",
            "check_second(i, names, rows)?; Ok(rows[i])",
            "table.check_index(i)?; Ok(table.index.rows[i])",
            "if !has(rows, i) { return Err(E); } Ok(rows[i])",
            "table.check(i)?; Ok(table.rows[i])",
            "if table.has(i) { Ok(table.rows[i]) } else { Err(E) }",
            "table.check(i)?; table.rows.push(3); Ok(table.rows[i])",
        ],
    );
}

#[test]
fn an_index_that_may_not_be_there() {
    finds(
        1,
        "i: usize, rows: &[u8], names: &mut Vec<u8>, table: &mut Table",
        &[
            "Ok(rows[i])",
            "if i >= names.len() { return Err(E); } Ok(rows[i])",
            "if i > rows.len() { return Err(E); } Ok(rows[i])",
            "Ok(rows[i.min(rows.len())])",
            "if i > 100 { return Err(E); } Ok(rows[i])",
            "if i > rows.len() - 0 { return Err(E); } Ok(rows[i])",
            "if i > rows.len().saturating_sub(1) { return Err(E); } Ok(rows[i])",
            "if i >= rows.len() * 2 { return Err(E); } Ok(rows[i])",
            "if i >= rows.len() + 1 { return Err(E); } Ok(rows[i])",
            "if i >= names.capacity() { return Err(E); } Ok(names[i])",
            "if i < rows.len() { return Err(E); } Ok(rows[i])",
            "if i / 2 >= rows.len() { return Err(E); } Ok(rows[i])",
            "if i / 2 > rows.len() - 1 { return Err(E); } Ok(rows[i])",
            "if i as u8 as usize >= rows.len() { return Err(E); } Ok(rows[i])",
            "if i - 5 >= rows.len() { return Err(E); } Ok(rows[i])",
            "if i + 1 < rows.len() { return Ok(rows[i]); } Err(E)",
            "if i + 1 > rows.len() { return Err(E); } Ok(rows[i])",
            "if i >= lib::make().len() { return Err(E); } Ok(lib::other()[i])",
            "if i >= rows.len() + names.len() { return Err(E); } Ok(rows[i])",
            "if i >= table.rows.len() { return Err(E); } Ok(table.other[i])",
            "if i >= table.limit { return Err(E); } Ok(table.rows[i])",
            // Something took items out of it.
            "if i >= names.len() { return Err(E); } names.clear(); Ok(names[i])",
            "let count = names.len(); names.clear(); if i < count { Ok(names[i]) } else { Err(E) }",
            "let at = names.iter().position(|one| *one == 3).ok_or(E)?; names.pop(); Ok(names[at])",
            "let count = names.len(); names.pop(); let last = count - 1; Ok(names[last])",
            "let all = &*names; if i >= all.len() { return Err(E); } names.pop(); Ok(names[i])",
            "let all = &mut *names; if i >= all.len() { return Err(E); } all.clear(); Ok(names[i])",
            "let count = names.len(); if i >= count { return Err(E); } loop { names.pop(); if names[i] == 3 { break; } } Err(E)",
            // Somebody else can do that.
            "if i >= table.cell.borrow().len() { return Err(E); } table.cell.borrow_mut().clear(); Ok(table.cell.borrow()[i])",
            "if i >= table.cell.borrow().len() { return Err(E); } table.clear(); Ok(table.cell.borrow()[i])",
            "let at = table.cell.borrow().iter().position(|one| *one == 3).ok_or(E)?; table.clear(); Ok(table.cell.borrow()[at])",
            "for (i, name) in names.drain(..).enumerate() { if name == 3 { return Ok(names[i]); } } Err(E)",
            // The number is another one now.
            "let mut i = i; if i >= rows.len() { return Err(E); } i += 1; Ok(rows[i])",
        ],
    );
}

#[test]
fn a_function_that_checks_something_else() {
    finds(
        1,
        "i: usize, rows: &[u8], names: &mut Vec<u8>, table: &mut Table",
        &[
            "check(i, names)?; Ok(rows[i])",
            "check_second(i, rows, names)?; Ok(rows[i])",
            "table.check_index(i)?; Ok(table.rows[i])",
            "table.check_index(i)?; table.index.rows.pop(); Ok(table.index.rows[i])",
            "table.check_cell(i)?; table.clear(); Ok(table.cell.borrow()[i])",
            "check(i, names)?; names.clear(); Ok(names[i])",
            "check(i, &table.rows)?; Ok(table.other[i])",
            "let _ = check(i, rows); Ok(rows[i])",
            "check_or_same(i, rows)?; Ok(rows[i])",
            "check_and_clear(i, names)?; Ok(names[i])",
            "table.check(i)?; Ok(table.other[i])",
            "table.check(i)?; table.rows.pop(); Ok(table.rows[i])",
            "table.check(i)?; *table = Table::new(); Ok(table.rows[i])",
            "table.check_limit(i)?; Ok(table.rows[i])",
            "let other = Table::new(); other.check(i)?; Ok(table.rows[i])",
        ],
    );
}
