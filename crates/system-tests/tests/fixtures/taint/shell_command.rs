use actix_web::web;
use std::process::Command;

pub fn ping(
    form: web::Form<Ping>, // route: command-injection
) -> Output {
    let line = format!("ping -c 1 {}", form.host); // route: command-injection
    Command::new("sh").arg("-c").arg(line).output() // expect: command-injection
}

pub fn disk_space() -> Output {
    Command::new("sh").arg("-c").arg("df -h | tail -n 1").output()
}
