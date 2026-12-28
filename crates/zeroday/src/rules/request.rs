use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, parse_to_number, web_request_params,
};

/// Reports a request that the server sends to an address with text from a visitor.
/// The visitor can then make the server talk to machines that only it can reach, or
/// call another part of an API.
///
/// To fix it, only allow a fixed list of values, or escape the text, for example
/// with `urlencoding::encode`. If visitors may choose the whole address, also make
/// sure that it is not one inside your own network.
///
/// A number counts as safe here. That is also so for an `IpAddr` from a visitor.
pub struct RequestForgery;

const IS_FIXED: &str = "Is every part of the address in `matched` that the user of the program can \
                        choose either checked against a fixed list of allowed values that stops \
                        the function, or escaped, so that it cannot change the host or the path \
                        or add a parameter?";

impl Plugin for RequestForgery {
    fn id(&self) -> &'static str {
        "request-forgery"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let address = Taint::new()
            .source(web_request_params())
            .sink(call("reqwest::Client::get").arg(0))
            .cleaned_by(parse_to_number())
            .cleaned_by(call("urlencoding::encode"))
            .cleaned_by(call("form_urlencoded::byte_serialize"));
        for route in cx.taint(address) {
            out.report_route(&route, "a visitor can change where this request goes")
                .dismiss_if_yes("is_fixed", IS_FIXED);
        }
    }

    fn examples(&self) -> Vec<Example> {
        let bug = |code| Example::bug("is_fixed", code);
        let safe = |code| Example::safe("is_fixed", code);
        vec![
            bug(r#"
async fn preview(Query(p): Query<Params>) -> Result<String, Error> {
    Ok(reqwest::get(&p.url).await?.text().await?)
}"#),
            // The visitor can add a parameter, or leave the folder with `../`.
            bug(r#"
async fn image(Query(p): Query<Params>, client: Data<Client>) -> Result<Bytes, Error> {
    let format = p.format.unwrap_or("jpg".to_string());
    let url = format!("{IMAGES}/image/process.{format}?src={}", encode(&p.name));
    Ok(client.get(url).send().await?.bytes().await?)
}"#),
            // `https://api.example.com.evil.com` starts the same.
            bug(r#"
async fn fetch(Query(p): Query<Params>, client: Data<Client>) -> Result<String, Error> {
    if !p.url.starts_with("https://api.example.com") { return Err(Error::BadUrl); }
    Ok(client.get(&p.url).send().await?.text().await?)
}"#),
            // So does the end of `evilexample.com`.
            bug(r#"
async fn fetch(Json(body): Json<Hook>, client: Data<Client>) -> Result<(), Error> {
    let url = Url::parse(&body.url)?;
    if !url.host_str().unwrap_or("").ends_with("example.com") { return Err(Error::BadUrl); }
    client.post(url).json(&body.event).send().await?;
    Ok(())
}"#),
            // `join` with a whole address replaces the first one.
            bug(r#"
async fn page(Path(name): Path<String>, client: Data<Client>) -> Result<String, Error> {
    let url = Url::parse("https://docs.example.com/pages/")?.join(&name)?;
    Ok(client.get(url).send().await?.text().await?)
}"#),
            bug(r#"
async fn status(Path(shop): Path<String>) -> Result<String, Error> {
    let url = format!("https://{shop}.example.com/status");
    Ok(reqwest::get(url).await?.text().await?)
}"#),
            bug(r#"
async fn import(Json(body): Json<Import>) -> Result<String, Error> {
    let url = Url::parse(&body.url)?;
    if url.scheme() != "https" { return Err(Error::BadUrl); }
    Ok(reqwest::get(url).await?.text().await?)
}"#),
            // Only one of the two is escaped.
            bug(r#"
async fn file(Path((repo, name)): Path<(String, String)>) -> Result<Bytes, Error> {
    let url = format!("{FILES}/{repo}/{}", urlencoding::encode(&name));
    Ok(reqwest::get(url).await?.bytes().await?)
}"#),
            // It goes on after the warning.
            bug(r#"
async fn call(Query(p): Query<Params>) -> Result<String, Error> {
    if !HOSTS.contains(&p.host.as_str()) { warn!("unknown host {}", p.host); }
    let url = format!("https://{}/health", p.host);
    Ok(reqwest::get(url).await?.text().await?)
}"#),
            safe(
                r#"
async fn image(Query(p): Query<Params>, client: Data<Client>) -> Result<Bytes, Error> {
    if !matches!(p.format.as_str(), "jpg" | "png" | "webp") { return Err(Error::BadFormat); }
    let url = format!("{IMAGES}/image/process.{}", p.format);
    Ok(client.get(url).send().await?.bytes().await?)
}"#,
            ),
            safe(
                r#"
async fn call(Query(p): Query<Params>) -> Result<String, Error> {
    if !HOSTS.contains(&p.host.as_str()) { return Err(Error::BadHost); }
    let url = format!("https://{}/health", p.host);
    Ok(reqwest::get(url).await?.text().await?)
}"#,
            ),
            safe(
                r#"
async fn search(Query(p): Query<Params>) -> Result<String, Error> {
    let words = utf8_percent_encode(&p.words, NON_ALPHANUMERIC);
    let url = format!("https://api.example.com/search?q={words}");
    Ok(reqwest::get(url).await?.text().await?)
}"#,
            ),
            safe(
                r#"
async fn status(Path(region): Path<String>) -> Result<String, Error> {
    let host = match region.as_str() {
        "eu" | "us" => format!("{region}.example.com"),
        _ => return Err(Error::NotFound),
    };
    Ok(reqwest::get(format!("https://{host}/status")).await?.text().await?)
}"#,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(RequestForgery).examples_fit();
    }

    /// Counts what is reported for a visitor's `p.url` and `p.id: u64`.
    fn finds(code: &str, count: usize) {
        let code = format!(
            "struct Params {{ url: String, id: u64 }}
            async fn f(Query(p): Query<Params>, s: State<App>) {{ {code}; }}
            struct App {{ http: reqwest::Client, agent: ureq::Agent, map: HashMap<String, u8> }}"
        );
        check(RequestForgery).file("src/lib.rs", &code).finds(count);
    }

    #[test]
    fn clients_are_known() {
        for code in [
            "reqwest::get(&p.url)",
            "reqwest::blocking::get(&p.url)",
            "reqwest::Client::new().get(&p.url).send()",
            "s.http.request(Method::GET, &p.url)",
            "s.agent.post(&p.url).send_empty()",
            "let c = reqwest::Client::builder().timeout(t).build()?; c.get(&p.url)",
            "let c = reqwest::ClientBuilder::new().build().unwrap(); c.head(&p.url)",
            "let c = reqwest_middleware::ClientBuilder::new(a).with(b).build(); c.get(&p.url)",
            "reqwest::Request::new(Method::GET, Url::parse(&p.url)?)",
            "http::Request::builder().method(\"GET\").uri(&p.url).body(b)",
            "ureq::get(&p.url).call()",
            "ureq::request(\"GET\", &p.url)",
            "tokio_tungstenite::connect_async(&p.url)",
            "awc::Client::default().ws(&p.url)",
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn only_the_address_counts() {
        for code in [
            "s.http.get(URL).query(&[(\"q\", &p.url)]).send()",
            "s.http.post(URL).body(p.url).send()",
            "s.http.get(URL).header(\"a\", &p.url).send()",
            "s.http.get(format!(\"{URL}/{}\", p.id)).send()",
            "s.http.get(format!(\"{URL}/{}\", urlencoding::encode(&p.url))).send()",
            "s.map.get(&p.url)",
            "let r = s.http.get(URL).send().await?; r.headers().get(&p.url)",
            "let r = http::Request::builder().uri(URL); r.headers_ref().get(&p.url)",
        ] {
            finds(code, 0);
        }
    }
}
