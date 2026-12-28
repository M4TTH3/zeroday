use bytes::Bytes;
use http::Request;

/// The program makes this request itself, so nobody else chose what is in it.
pub fn send(request: Request<Bytes>) {
    sqlx::query(request.uri().path());
}

pub fn sync(names: &[String]) {
    send(Request::builder().uri(ADDRESS).body(encode(names)));
}

/// Nobody calls this one here, so a web framework does.
pub fn answer(
    request: Request<Bytes>, // route: sql-injection
) {
    sqlx::query(request.uri().path()); // expect: sql-injection
}
