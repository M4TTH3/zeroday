pub fn in_arguments(x: Option<u8>) -> String {
    format!("{}", x.unwrap()) // expect: unwrap
}

pub fn in_a_macro_in_a_macro(x: Option<u8>) {
    println!("{}", format!("{}", x.unwrap())); // expect: unwrap
}

pub fn in_a_list(x: Option<u8>) -> Vec<u8> {
    vec![x.unwrap(); 3] // expect: unwrap
}

pub fn in_a_condition(x: Option<Option<u8>>) -> bool {
    matches!(x.unwrap(), Some(1)) // expect: unwrap
}

pub fn in_an_object(x: Option<u8>) -> Value {
    json!({
        "a": x.unwrap(), // expect: unwrap
        "b": {
            "c": [null, { "d": x.unwrap() }], // expect: unwrap
        },
    })
}

pub fn only_text() {
    println!("x.unwrap()");
}
