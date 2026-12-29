pub struct SqliteEventCacheStore {
    db: rusqlite::Connection,
}

impl EventCacheStore for SqliteEventCacheStore {
    fn find_event_relations(&self, event: &str, kinds: Option<&[Kind]>) -> Result<Rows> {
        let mut only = String::new();
        if let Some(kinds) = compute_filters_string(kinds) {
            let kinds: Vec<_> = kinds.into_iter().map(|kind| format!("\"{kind}\"")).collect();
            only = format!(" AND rel_type IN ({})", kinds.join(", "));
        }
        let query = format!("SELECT content FROM events WHERE relates_to = ?{only}");
        self.db.prepare(&query)?.query([event]) // expect: matrix
    }
}

fn compute_filters_string(kinds: Option<&[Kind]>) -> Option<Vec<String>> {
    kinds.map(|kinds| kinds.iter().map(|kind| kind.to_string()).collect())
}
