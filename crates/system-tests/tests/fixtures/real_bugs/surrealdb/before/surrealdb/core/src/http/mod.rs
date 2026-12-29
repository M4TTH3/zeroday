impl HttpClient {
    pub fn new_with_redirect_policy(rules: Vec<NetTarget>) -> reqwest::Result<Client> {
        let policy = Policy::custom(move |attempt| {
            let url = attempt.url();
            let host = url.host_str().unwrap_or("");
            let Ok(target) = NetTarget::from_str(host) else {
                return attempt.stop();
            };
            let is_allowed = rules.iter().any(|rule| rule.matches(&target)); // expect: surrealdb
            match is_allowed {
                true => attempt.follow(),
                false => attempt.stop(),
            }
        });
        Client::builder().redirect(policy).build()
    }
}
