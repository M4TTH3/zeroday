use anyhow::{Result, bail};

use crate::db::Shop;

fn check(code: &str) -> Result<()> {
    if code.len() == 8 { Ok(()) } else { bail!("no such voucher") }
}

trait OrTellThem {
    fn or_tell_them(self, text: &str) -> Result<()>;
}

impl OrTellThem for Result<()> {
    fn or_tell_them(self, text: &str) -> Result<()> {
        self.map_err(|error| error.context(text.to_owned()))
    }
}

pub fn redeem(shop: &Shop, code: &str) -> Result<u32> {
    check(code).or_tell_them("ask for a new one")?;
    Ok(shop.discount(code))
}

pub fn redeem_quietly(shop: &Shop, code: &str) -> Result<u32> {
    if let Err(error) = check(code) { // expect: look-at-the-voucher
        eprintln!("{error}");
    }
    Ok(shop.discount(code))
}

pub fn redeem_one_of(shop: &Shop, codes: &[String]) -> Result<u32> {
    let mut good = None;
    for code in codes {
        if check(code).is_ok() {
            good = Some(code);
        }
    }
    let Some(code) = good else {
        bail!("none of them is good");
    };
    Ok(shop.discount(code))
}
