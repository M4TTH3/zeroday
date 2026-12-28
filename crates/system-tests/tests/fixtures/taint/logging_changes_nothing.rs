use axum::extract::Query;
use tracing::{info, warn};

/// `file.path` is only a label here, and nothing in the `file` of this function.
pub fn list(Query(p): Query<Params>, file: Config) -> Result<Vec<u8>, Error> {
    info!(file.path = %p.name, ?p, "asked for a file");
    std::fs::read(file.path)
}

/// What a log line calls is still read.
pub fn show(
    Query(p): Query<Params>, // route: path-traversal
) {
    warn!(%p.id, size = ?std::fs::read(p.name), "slow"); // expect: path-traversal
}
