use axum::extract::Path;
use axum::http::HeaderMap;

pub struct Job {
    folder: String,
}

struct Headers(HeaderMap);

struct Unpacker;

impl Unpacker {
    fn extract(&self, job: &Job) {
        std::fs::read(&job.folder);
    }

    fn unpack(&self, job: &Job) { // route: path-traversal
        std::fs::read(&job.folder); // expect: path-traversal
    }
}

// Nobody says what `tool` is, but `Headers` are no `Job`.
pub async fn trace(names: HeaderMap) {
    let tool = opentelemetry::global::propagator();
    tool.extract(&Headers(names));
}

pub async fn unpack(Path(folder): Path<String>) { // route: path-traversal
    let tool = unknown::tool();
    tool.unpack(&Job { folder }); // route: path-traversal
}
