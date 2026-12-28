//! Calls to `unwrap` that must be found, next to code that only looks like one.

use std::collections::HashMap;

pub fn simple(x: Option<u8>) -> u8 {
    x.unwrap() // expect: unwrap
}

pub fn on_the_last_line_of_a_chain(names: &HashMap<u8, String>) -> usize {
    names
        .get(&1)
        .map(|name| name.len())
        .unwrap() // expect: unwrap
}

pub fn two_on_one_line(x: Option<Option<u8>>) -> u8 {
    x.unwrap().unwrap() // expect: unwrap, unwrap
}

pub fn inside_a_closure(list: Vec<Option<u8>>) -> Vec<u8> {
    list.into_iter().map(|x| x.unwrap()).collect() // expect: unwrap
}

pub fn as_a_function(x: Option<u8>, list: Vec<Option<u8>>) -> Vec<u8> {
    Option::unwrap(x); // expect: unwrap
    list.into_iter().map(Option::unwrap).collect() // expect: unwrap
}

pub fn unusual_spelling(x: Option<u8>) -> u8 {
    x.r#unwrap() // expect: unwrap
}

// Never call x.unwrap() here.
pub fn only_text() -> &'static str {
    "try x.unwrap() instead"
}

pub fn other_methods(x: Option<u8>) -> u8 {
    x.unwrap_or(1) + x.unwrap_or_default() + x.expect("a number")
}

pub struct Gift {
    pub unwrap: u8,
}

pub fn field_with_that_name(gift: Gift) -> u8 {
    gift.unwrap
}
