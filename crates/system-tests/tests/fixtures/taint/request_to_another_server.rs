use axum::extract::{Query, State};

pub struct App {
    client: reqwest::Client,
}

pub async fn image(
    State(app): State<App>,
    Query(p): Query<Params>, // route: request-forgery
) -> Result<Bytes, Error> {
    let url = address(&p.name, &p.format); // route: request-forgery
    Ok(app.client.get(url).send().await?.bytes().await?) // expect: request-forgery
}

fn address(
    name: &str, // route: request-forgery
    format: &str,
) -> String {
    format!("http://images.internal/process.{format}?src={name}") // route: request-forgery
}

/// This does not escape `..`, but it is in the parameters.
pub async fn escaped(State(app): State<App>, Query(p): Query<Params>) -> Result<Bytes, Error> {
    let url = format!("http://images.internal/a?{}", serde_urlencoded::to_string(&p)?);
    Ok(app.client.get(url).query(&[("size", &p.size)]).send().await?.bytes().await?)
}
