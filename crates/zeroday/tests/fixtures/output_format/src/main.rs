struct Cache;

impl Cache {
    fn get(&self, id: u8) -> Option<u8> {
        Some(id)
    }

    fn show(&self, id: u8) -> u8 {
        self.get(id).unwrap()
    }
}

fn main() {
    println!("{}", Cache.show(1));
}
