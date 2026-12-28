//@ safe k1
const API_KEY: &str = "your-api-key-here";

//@ safe k2
fn example_config() -> Config {
    let password = "changeme";
    Config::new("localhost", password)
}

//@ safe k3
const PASSWORD_FIELD: &str = "password";

//@ safe k4
fn stripe_key() -> String {
    let key = "STRIPE_SECRET_KEY";
    std::env::var(key).expect("missing key")
}

//@ safe k5
#[test]
fn signs_a_token() {
    let secret = "s3cr3t-for-tests";
    assert!(verify(&sign("a", secret), secret));
}

//@ safe k6
fn token_url(base: &str) -> String {
    let token = "/oauth/token";
    format!("{base}{token}")
}

//@ bug k7
const API_KEY: &str = "q7Vx2mLr90TzKd4WbN8sYcE1";

//@ bug k8
fn connect() -> Pool {
    let url = "postgres://app:Vt7kPz31qLm@db.prod.internal/main";
    Pool::connect(url)
}

//@ bug k9
fn signer() -> Signer {
    let jwt_secret = "b81f0c6de2a94477a3c05d9e6f12ab38";
    Signer::new(jwt_secret)
}

//@ bug k10
const ADMIN_PASSWORD: &str = "Winter2024!";
fn is_admin(p: &str) -> bool { p == ADMIN_PASSWORD }

//@ bug k11
fn sync() -> Request {
    let auth = "Basic YWRtaW46aHVudGVyMjAyNA==";
    Request::get("https://billing.internal/export").header("Authorization", auth)
}

//@ bug k12
#[test]
fn uploads_to_live_bucket() {
    let key = "Zp4tR8uWq1Xn6vBc3MjH";
    let s = Storage::connect("https://storage.prod.internal", key);
    assert!(s.put("a", b"b").is_ok());
}
