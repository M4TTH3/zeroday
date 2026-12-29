#[derive(Default)]
pub struct WWWAuthenticateParams {
    pub resource_metadata_url: Option<Url>,
    pub error: Option<String>,
}

/// Another type with an `error`, but without an address.
pub struct Answer {
    pub error: Option<String>,
    pub text: String,
}

pub struct AuthorizationManager {
    base_url: Url,
    http: OAuthHttpClient,
}

impl AuthorizationManager {
    async fn fetch_resource_metadata_url(&self, response: Response) -> Result<Metadata, Error> {
        for value in response.headers().get_all(WWW_AUTHENTICATE) {
            let params = Self::extract(value.to_str()?, &self.base_url);
            if let Some(url) = params.resource_metadata_url {
                return self.discovery_get(&url).await;
            }
        }
        Err(Error::NoMetadata)
    }

    fn extract(header: &str, base: &Url) -> WWWAuthenticateParams {
        let mut params = WWWAuthenticateParams::default();
        if let Some(value) = header.strip_prefix("resource_metadata=") {
            params.resource_metadata_url = Self::resolve_resource_metadata_url(value, base);
        } else if let Some(value) = header.strip_prefix("error=") {
            params.error = Some(value.to_string());
        }
        params
    }

    fn resolve_resource_metadata_url(value: &str, base: &Url) -> Option<Url> {
        let url = Url::parse(value).or_else(|_| base.join(value)).ok()?;
        Self::is_same_origin_resource_metadata_url(base, &url).then_some(url)
    }

    fn is_same_origin_resource_metadata_url(base: &Url, url: &Url) -> bool {
        base.origin() == url.origin()
    }

    async fn discovery_get(&self, url: &Url) -> Result<Metadata, Error> {
        self.http.execute(Request::builder().uri(url.as_str()).body(vec![])).await
    }
}
