impl HttpClient {
    pub fn new_with_redirect_policy(rules: Vec<NetTarget>) -> reqwest::Result<Client> {
        let policy = Policy::custom(move |attempt| {
            let url = attempt.url();
            let Some(host) = url.host() else {
                return attempt.stop();
            };
            let target = NetTarget::Host(host.to_owned(), url.port_or_known_default());
            let is_allowed = rules.iter().any(|rule| rule.matches(&target));
            match is_allowed {
                true => attempt.follow(),
                false => attempt.stop(),
            }
        });
        Client::builder().redirect(policy).build()
    }
}
