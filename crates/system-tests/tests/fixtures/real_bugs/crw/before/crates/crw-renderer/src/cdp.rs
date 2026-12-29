impl CdpRenderer {
    async fn fetch_inner(&self, url: &str) -> Result<Page> {
        self.conn.send("Page.navigate", json!({ "url": url })).await?; // expect: crw
        self.conn.read_page().await
    }
}
