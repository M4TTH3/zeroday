pub struct Handler;

impl Handler {
    pub fn show(&self, id: Option<u8>) -> u8 {
        id.unwrap() // expect: unwrap
    }
}
