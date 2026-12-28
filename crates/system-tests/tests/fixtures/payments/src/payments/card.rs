use stripe::Charge;

pub fn pay() {
    Charge::create(100);
}
