pub fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true) // expect: no-certificate-check
        .build()
}

pub fn client_for(args: &Args) -> reqwest::Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder();
    if args.insecure {
        builder = builder.danger_accept_invalid_certs(true);
    }
    builder.build()
}
