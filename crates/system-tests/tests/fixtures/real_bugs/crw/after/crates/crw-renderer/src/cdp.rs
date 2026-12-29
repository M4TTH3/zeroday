impl CdpRenderer {
    async fn fetch_inner(&self, url: &str) -> Result<Page> {
        let page = async {
            self.conn.send("Page.navigate", json!({ "url": url })).await?;
            self.conn.read_page().await
        };
        tokio::select! {
            page = page => page,
            _ = run_intercept_pump(&self.conn) => Err(Error::Closed),
        }
    }
}

async fn run_intercept_pump(conn: &CdpConnection) {
    while let Some(request) = conn.next_request().await {
        match validate_safe_host_resolved(&request.url).await {
            Ok(()) => conn.send("Fetch.continueRequest", &request.id).await,
            Err(_) => conn.send("Fetch.failRequest", &request.id).await,
        }
    }
}
