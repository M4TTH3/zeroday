pub fn help(x: Option<u8>) {
    x.unwrap(); // expect: unwrap-in-tests
}
