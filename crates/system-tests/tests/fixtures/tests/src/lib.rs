pub fn real(x: Option<u8>) -> u8 {
    x.unwrap() // expect: unwrap, unwrap-in-tests
}

#[cfg(test)]
mod helpers;

#[cfg(test)]
mod tests {
    fn helper(x: Option<u8>) {
        x.unwrap(); // expect: unwrap-in-tests
    }

    #[test]
    fn works() {
        Some(1).unwrap(); // expect: unwrap-in-tests
    }
}

#[cfg(not(test))]
pub fn not_a_test(x: Option<u8>) -> u8 {
    x.unwrap() // expect: unwrap, unwrap-in-tests
}
