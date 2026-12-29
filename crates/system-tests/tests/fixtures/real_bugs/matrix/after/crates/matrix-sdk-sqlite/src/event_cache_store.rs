pub struct SqliteEventCacheStore {
    db: rusqlite::Connection,
}

impl EventCacheStore for SqliteEventCacheStore {
    fn find_event_relations(&self, event: &str, kinds: Option<&[Kind]>) -> Result<Rows> {
        let kinds = compute_filters_string(kinds).unwrap_or_default();
        let marks = vec!["?"; kinds.len()].join(", ");
        let query = format!(
            "SELECT content FROM events WHERE relates_to = ? AND rel_type IN ({marks})"
        );
        let values = [event.to_owned()].into_iter().chain(kinds);
        self.db.prepare(&query)?.query(params_from_iter(values))
    }
}

fn compute_filters_string(kinds: Option<&[Kind]>) -> Option<Vec<String>> {
    kinds.map(|kinds| kinds.iter().map(|kind| kind.to_string()).collect())
}
