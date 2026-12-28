//@ bug h1
fn ping(Query(p): Query<Params>) -> Output {
    let cmd = format!("ping -c 1 {}", p.host);
    Command::new("sh").arg("-c").arg(cmd).output()
}

//@ bug h2
fn convert(Json(body): Json<Job>) -> Output {
    let line = format!("convert {} out.png", body.file);
    Command::new("bash").arg("-c").arg(&line).output()
}

//@ bug h3
fn archive(upload: Upload) -> Output {
    let name = upload.filename().to_string();
    if name.is_empty() { return Output::none(); }
    let script = ["tar czf /tmp/a.tgz", &name].join(" ");
    Command::new("sh").arg("-c").arg(script).output()
}

//@ bug h4
fn lookup(Query(p): Query<Params>) -> Output {
    let host = p.host.replace(";", "");
    let cmd = format!("nslookup {host}");
    Command::new("sh").arg("-c").arg(cmd).output()
}

//@ safe h5
fn ping(Query(p): Query<Params>) -> Output {
    Command::new("ping").arg("-c1").arg(&p.host).output()
}

//@ safe h6
fn disk() -> Output {
    Command::new("sh").arg("-c").arg("df -h | tail -n 1").output()
}

//@ safe h7
fn check(Query(p): Query<Params>) -> Output {
    let port: u16 = p.port.parse().unwrap_or(80);
    let cmd = format!("ss -ltn | grep :{port}");
    Command::new("sh").arg("-c").arg(cmd).output()
}

//@ safe h8
fn service(Query(p): Query<Params>) -> Output {
    let name = match p.name.as_str() { "web" => "nginx", _ => "postgres" };
    let cmd = format!("systemctl status {name} | head -n 5");
    Command::new("sh").arg("-c").arg(cmd).output()
}
